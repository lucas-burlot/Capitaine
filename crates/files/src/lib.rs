//! The project's files: directory listings, the file list for the search, git colors, and the
//! file operations of the explorer.

pub mod editor;
pub mod explorer;
pub mod fuzzy;
mod lsp;
pub mod preview;
pub mod search;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub path: PathBuf,
    /// From the project root, `/`-separated.
    pub rel_path: String,
    pub is_dir: bool,
}

fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default()
}

/// Natural order: `file2` before `file10`, case ignored.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        n.push(c);
                        it.next();
                    }
                    n
                };
                let (na, nb) = (take(&mut a), take(&mut b));
                let order = na
                    .trim_start_matches('0')
                    .len()
                    .cmp(&nb.trim_start_matches('0').len())
                    .then(na.trim_start_matches('0').cmp(nb.trim_start_matches('0')));
                if order != std::cmp::Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != std::cmp::Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// A folder's entries, folders first, `.git` left out.
pub fn list_dir(root: &Path, dir: &Path) -> Vec<DirEntry> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut list: Vec<DirEntry> = entries
        .flatten()
        .filter(|e| e.file_name() != ".git")
        .map(|e| {
            let path = e.path();
            // A symlink shows as what it points to; a dangling one shows as a file.
            let is_dir = std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false);
            DirEntry {
                name: e.file_name().to_string_lossy().into_owned(),
                rel_path: rel_path(root, &path),
                path,
                is_dir,
            }
        })
        .collect();
    list.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| natural_cmp(&a.name, &b.name)));
    list
}

// The search keeps this many files at most; past that the project is mostly generated content.
const MAX_SEARCHED_FILES: usize = 100_000;
// Outside git, and inside git-ignored folders: skip the usual heavy, generated folders.
const SKIPPED_DIRS: [&str; 13] = [
    ".git",
    "node_modules",
    ".hg",
    ".svn",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
    ".venv",
    "venv",
    "__pycache__",
    "target",
    "vendor",
];

fn walk(root: &Path, from: &Path, limit: usize) -> Vec<String> {
    let mut files = Vec::new();
    let mut queue = VecDeque::from([from.to_path_buf()]);
    while let Some(dir) = queue.pop_front() {
        if files.len() >= limit {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            // Symlinked folders aren't followed: they can loop.
            if kind.is_dir() {
                if !SKIPPED_DIRS.contains(&entry.file_name().to_string_lossy().as_ref()) {
                    queue.push_back(entry.path());
                }
            } else {
                files.push(rel_path(root, &entry.path()));
            }
        }
    }
    files.truncate(limit);
    files
}

/// Every file of the project, project-relative and `/`-separated, for the file search and `@`.
pub fn project_files(root: &str) -> Vec<String> {
    let root_path = Path::new(root);
    let split = |s: Option<String>| -> Vec<String> {
        s.map(|s| s.split('\0').filter(|p| !p.is_empty()).map(String::from).collect()).unwrap_or_default()
    };
    // In a git repo: tracked and untracked files (fast, and what you usually mean)…
    let Some(listed) = git::git(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"]) else {
        return walk(root_path, root_path, MAX_SEARCHED_FILES);
    };
    // Tracked files deleted from the disk are still in the index.
    let deleted: HashSet<String> = split(git::git(root, &["ls-files", "-z", "--deleted"])).into_iter().collect();
    // …and the ignored ones. Ignored folders come whole (`dir/`), loose files one by one.
    let ignored =
        split(git::git(root, &["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"]));
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    // Loose ignored files (.env, local config…) are few and often what is looked for: they go first.
    for path in ignored.iter().filter(|p| !p.ends_with('/')).chain(
        listed
            .split('\0')
            .filter(|p| !p.is_empty() && !deleted.contains(*p))
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .iter(),
    ) {
        if seen.insert(path.clone()) {
            files.push(path.clone());
        }
    }
    // Ignored folders last, walked without the heavy generated ones.
    for dir in ignored.iter().filter(|p| p.ends_with('/')) {
        if files.len() >= MAX_SEARCHED_FILES {
            break;
        }
        let name = dir.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        if SKIPPED_DIRS.contains(&name) {
            continue;
        }
        for file in walk(root_path, &root_path.join(dir), MAX_SEARCHED_FILES - files.len()) {
            if seen.insert(file.clone()) {
                files.push(file);
            }
        }
    }
    files.truncate(MAX_SEARCHED_FILES);
    files
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Ignored,
    Conflict,
}

/// Working-tree status by project-relative path; folders reported whole end with `/`.
pub fn git_status(root: &str) -> HashMap<String, FileStatus> {
    let mut files = HashMap::new();
    let Some(repo_root) = git::repo_root(root) else { return files };
    let Some(out) = git::git(root, &["status", "--porcelain=v1", "-z", "--ignored"]) else { return files };
    let parts: Vec<&str> = out.split('\0').collect();
    let mut i = 0;
    while i < parts.len() {
        let record = parts[i];
        i += 1;
        if record.len() < 4 {
            continue;
        }
        let code = &record[..2];
        let repo_path = &record[3..];
        // Renames/copies carry the original path in the next NUL-separated field.
        if code.starts_with('R') || code.starts_with('C') {
            i += 1;
        }
        let status = match code {
            "!!" => FileStatus::Ignored,
            "??" => FileStatus::Untracked,
            _ if code.contains('U') || code == "AA" || code == "DD" => FileStatus::Conflict,
            _ if code.contains('A') => FileStatus::Added,
            _ if code.contains('D') => FileStatus::Deleted,
            _ if code.contains('R') => FileStatus::Renamed,
            _ => FileStatus::Modified,
        };
        // Paths come relative to the repo root; the project may be a sub-folder of it.
        let abs = Path::new(&repo_root).join(repo_path);
        let Ok(rel) = abs.strip_prefix(root) else { continue };
        let mut rel = rel.to_string_lossy().replace('\\', "/");
        if repo_path.ends_with('/') && !rel.ends_with('/') {
            rel.push('/');
        }
        files.insert(rel, status);
    }
    files
}

/// The status a row shows: its own, an ignored or untracked folder it's in, or (for a folder) the
/// most notable status beneath it.
pub fn status_of(statuses: &HashMap<String, FileStatus>, rel: &str, is_dir: bool) -> Option<FileStatus> {
    if let Some(s) = statuses.get(rel).or_else(|| statuses.get(&format!("{rel}/"))) {
        return Some(*s);
    }
    let mut prefix = rel;
    while let Some(at) = prefix.rfind('/') {
        prefix = &prefix[..at];
        if let Some(s @ (FileStatus::Ignored | FileStatus::Untracked)) = statuses.get(&format!("{prefix}/")) {
            return Some(*s);
        }
    }
    if !is_dir {
        return None;
    }
    let inside = format!("{rel}/");
    let mut found = None;
    for (path, status) in statuses {
        if !path.starts_with(&inside) || *status == FileStatus::Ignored {
            continue;
        }
        if *status == FileStatus::Conflict {
            return Some(FileStatus::Conflict);
        }
        found = Some(match found {
            Some(kept) if *status == FileStatus::Untracked => kept,
            _ => FileStatus::Modified,
        });
    }
    found
}

/// A single file or folder name: no separator, not `.` / `..`, nothing Windows refuses.
pub fn check_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Le nom est vide".into());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("Nom invalide".into());
    }
    if trimmed.contains(['/', '\\']) {
        return Err("Le nom ne peut pas contenir / ou \\".into());
    }
    if cfg!(windows) && trimmed.contains(['<', '>', ':', '"', '|', '?', '*']) {
        return Err("Le nom ne peut pas contenir < > : \" | ? *".into());
    }
    Ok(trimmed.to_string())
}

/// New empty file or folder `name` in `dir`; refuses to replace anything.
pub fn create(dir: &Path, name: &str, folder: bool) -> Result<PathBuf, String> {
    let path = dir.join(check_name(name)?);
    if path.symlink_metadata().is_ok() {
        return Err(format!("« {} » existe déjà", path.file_name().unwrap_or_default().to_string_lossy()));
    }
    let result = if folder {
        std::fs::create_dir(&path)
    } else {
        std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map(|_| ())
    };
    result.map_err(|e| e.to_string())?;
    Ok(path)
}

/// Renames in place (same folder).
pub fn rename(path: &Path, name: &str) -> Result<PathBuf, String> {
    let target = path.with_file_name(check_name(name)?);
    if target == path {
        return Ok(target);
    }
    // A change of case only is the same entry on case-insensitive disks (macOS, Windows).
    let same_ignoring_case = target.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase();
    if !same_ignoring_case && target.symlink_metadata().is_ok() {
        return Err(format!("« {} » existe déjà", target.file_name().unwrap_or_default().to_string_lossy()));
    }
    std::fs::rename(path, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

/// Copies a file or folder next to itself (`name copie.ext`, `name copie 2.ext`…); returns the copy.
pub fn duplicate(path: &Path) -> Result<PathBuf, String> {
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // A folder keeps its dots (`v1.2`): only a file's extension goes after "copie".
    let (stem, ext) = match name.rfind('.').filter(|at| *at > 0 && !meta.is_dir()) {
        Some(at) => (name[..at].to_string(), name[at..].to_string()),
        None => (name.clone(), String::new()),
    };
    for n in 1..1000 {
        let target =
            path.with_file_name(format!("{stem} copie{}{ext}", if n > 1 { format!(" {n}") } else { String::new() }));
        if target.symlink_metadata().is_ok() {
            continue;
        }
        copy_entry(path, &target).map_err(|e| e.to_string())?;
        return Ok(target);
    }
    Err("Trop de copies existent déjà".into())
}

/// Copies a file, a folder (recursively) or a link (as a link).
fn copy_entry(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = from.symlink_metadata()?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(from)?;
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, to);
        #[cfg(windows)]
        return if from.is_dir() {
            std::os::windows::fs::symlink_dir(target, to)
        } else {
            std::os::windows::fs::symlink_file(target, to)
        };
    }
    if meta.is_dir() {
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_entry(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    std::fs::copy(from, to).map(|_| ())
}

/// To the system trash, so a mistake can be undone.
pub fn trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

/// Beyond this the editor would crawl.
pub const MAX_EDITABLE_BYTES: u64 = 5 * 1024 * 1024;

pub enum FileContent {
    Text { content: String, modified: Option<std::time::SystemTime> },
    Binary,
    TooLarge(u64),
    Missing,
}

pub fn read_text(path: &Path) -> FileContent {
    let Ok(meta) = std::fs::metadata(path) else { return FileContent::Missing };
    if meta.len() > MAX_EDITABLE_BYTES {
        return FileContent::TooLarge(meta.len());
    }
    let Ok(bytes) = std::fs::read(path) else { return FileContent::Missing };
    // Same heuristic as git: a NUL byte early on means binary.
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return FileContent::Binary;
    }
    FileContent::Text { content: String::from_utf8_lossy(&bytes).into_owned(), modified: meta.modified().ok() }
}

pub fn modified_at(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Lower is better; None when `query` isn't a subsequence of `path`. Matches in the file name win.
pub fn fuzzy_score(path: &str, query: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(path.matches('/').count() * 100 + path.len());
    }
    if let Some(at) = path.rfind(query) {
        let in_name = !path[at..].contains('/');
        return Some(if in_name { 0 } else { 50 } + at);
    }
    let mut chars = path.char_indices();
    let mut first = None;
    let mut last = 0;
    for q in query.chars() {
        let (i, _) = chars.find(|(_, c)| *c == q)?;
        first.get_or_insert(i);
        last = i;
    }
    Some(1000 + last - first.unwrap_or(0))
}

#[cfg(test)]
mod tests {
    #[test]
    fn duplicates_files_and_folders() {
        let dir = std::env::temp_dir().join(format!("capitaine-dup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("v1.2/sub")).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("v1.2/sub/b.txt"), "b").unwrap();
        assert_eq!(super::duplicate(&dir.join("a.txt")).unwrap(), dir.join("a copie.txt"));
        assert_eq!(super::duplicate(&dir.join("a.txt")).unwrap(), dir.join("a copie 2.txt"));
        let copy = super::duplicate(&dir.join("v1.2")).unwrap();
        assert_eq!(copy, dir.join("v1.2 copie"));
        assert_eq!(std::fs::read_to_string(copy.join("sub/b.txt")).unwrap(), "b");
        std::fs::remove_dir_all(dir).unwrap();
    }

    use super::*;

    #[test]
    fn sorts_and_matches() {
        assert_eq!(natural_cmp("file2", "file10"), std::cmp::Ordering::Less);
        assert_eq!(natural_cmp("B", "a"), std::cmp::Ordering::Greater);
        assert!(check_name("a/b").is_err());
        assert_eq!(fuzzy_score("src/chat/fold.rs", "fold"), Some(9));
        let mut statuses = HashMap::new();
        statuses.insert("target/".to_string(), FileStatus::Ignored);
        statuses.insert("src/a.rs".to_string(), FileStatus::Modified);
        assert_eq!(status_of(&statuses, "target/debug/x", false), Some(FileStatus::Ignored));
        assert_eq!(status_of(&statuses, "src", true), Some(FileStatus::Modified));
        assert_eq!(status_of(&statuses, "README.md", false), None);
    }

    #[test]
    fn creates_and_renames() {
        let dir = std::env::temp_dir().join(format!("capitaine-files-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = create(&dir, "a.txt", false).unwrap();
        assert!(create(&dir, "a.txt", false).is_err());
        let renamed = rename(&file, "b.txt").unwrap();
        assert!(renamed.exists() && !file.exists());
        create(&dir, "sub", true).unwrap();
        let names: Vec<String> = list_dir(&dir, &dir).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["sub", "b.txt"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
