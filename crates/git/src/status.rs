//! Where the repository stands: branch, upstream, ahead / behind, and the staged, unstaged and
//! conflicted changes, with the merge or rebase in progress.

use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchInfo {
    /// None: detached HEAD.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Files with changes (staged, unstaged or untracked).
    pub changes: u32,
}

/// None when the folder isn't in a git repository.
pub fn branch_info(cwd: &str) -> Option<BranchInfo> {
    let output = git(cwd, &["status", "--porcelain=v2", "--branch", "--untracked-files=normal"])?;
    Some(parse_status(&output))
}

pub(crate) fn parse_status(output: &str) -> BranchInfo {
    let mut info = BranchInfo::default();
    for line in output.lines() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            info.branch = (head != "(detached)").then(|| head.to_string());
        } else if let Some(upstream) = line.strip_prefix("# branch.upstream ") {
            info.upstream = Some(upstream.to_string());
        } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
            let (ahead, behind) = parse_ab(ab);
            info.ahead = ahead;
            info.behind = behind;
        } else if !line.starts_with('#') && !line.is_empty() {
            info.changes += 1;
        }
    }
    info
}

pub(crate) fn parse_ab(ab: &str) -> (u32, u32) {
    let mut ahead = 0;
    let mut behind = 0;
    for part in ab.split_whitespace() {
        if let Some(n) = part.strip_prefix('+') {
            ahead = n.parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix('-') {
            behind = n.parse().unwrap_or(0);
        }
    }
    (ahead, behind)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Untracked,
    Conflict,
}

impl ChangeKind {
    fn of(code: char) -> Self {
        match code {
            'A' => Self::Added,
            'D' => Self::Deleted,
            'R' => Self::Renamed,
            'C' => Self::Copied,
            'T' => Self::TypeChanged,
            _ => Self::Modified,
        }
    }

    /// The letter shown next to a file.
    pub fn letter(self) -> &'static str {
        match self {
            Self::Modified | Self::TypeChanged => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed | Self::Copied => "R",
            Self::Untracked => "U",
            Self::Conflict => "!",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Repo-relative, `/`-separated.
    pub path: String,
    pub orig_path: Option<String>,
    pub kind: ChangeKind,
    /// Line counts; None for binary or untracked files.
    pub added: Option<u32>,
    pub removed: Option<u32>,
    /// Conflicts only: git's two-letter code (`UU`, `AA`, `UD`…).
    pub conflict_code: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl Operation {
    pub(crate) fn command(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Merge => "Fusion",
            Self::Rebase => "Rebase",
            Self::CherryPick => "Cherry-pick",
            Self::Revert => "Revert",
        }
    }

    pub(crate) fn feminine(self) -> bool {
        self == Self::Merge
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoStatus {
    pub repo_root: String,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<Change>,
    pub unstaged: Vec<Change>,
    pub conflicts: Vec<Change>,
    /// More changes than the lists show.
    pub truncated: bool,
    pub stash_count: usize,
    pub operation: Option<(Operation, String)>,
    pub has_remote: bool,
}

/// `--numstat -z` output → added/removed line counts by path (None for binary files).
pub(crate) fn parse_numstat(out: &str) -> std::collections::HashMap<String, (Option<u32>, Option<u32>)> {
    let mut counts = std::collections::HashMap::new();
    let parts: Vec<&str> = out.split('\0').collect();
    let mut i = 0;
    while i < parts.len() {
        let record = parts[i];
        i += 1;
        if record.is_empty() {
            continue;
        }
        let fields: Vec<&str> = record.splitn(3, '\t').collect();
        let value = (fields.first().and_then(|a| a.parse().ok()), fields.get(1).and_then(|r| r.parse().ok()));
        match fields.get(2).filter(|p| !p.is_empty()) {
            Some(path) => {
                counts.insert(path.to_string(), value);
            }
            None => {
                // Renames: empty path, then the old and new paths as separate NUL fields.
                if let Some(new_path) = parts.get(i + 1) {
                    counts.insert(new_path.to_string(), value);
                }
                i += 2;
            }
        }
    }
    counts
}

pub fn repo_root(cwd: &str) -> Option<String> {
    git(cwd, &["rev-parse", "--show-toplevel"]).map(|s| s.trim().to_string())
}

/// Branch, upstream and the staged / unstaged / conflicted file lists of the repo containing `cwd`.
pub fn status(cwd: &str) -> Option<RepoStatus> {
    let root = repo_root(cwd)?;
    let r = root.as_str();
    let status = git(r, &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"])?;
    let unstaged_lines = parse_numstat(&git(r, &["diff", "--numstat", "-z"]).unwrap_or_default());
    let staged_lines = parse_numstat(&git(r, &["diff", "--cached", "--numstat", "-z"]).unwrap_or_default());
    let stash_count =
        git(r, &["stash", "list", "--format=%gd"]).map(|s| s.lines().filter(|l| !l.is_empty()).count()).unwrap_or(0);
    let has_remote = git(r, &["remote"]).is_some_and(|s| !s.trim().is_empty());
    let mut result = RepoStatus {
        repo_root: root.clone(),
        stash_count,
        operation: operation_in_progress(r),
        has_remote,
        ..Default::default()
    };

    let parts: Vec<&str> = status.split('\0').collect();
    let mut listed = 0;
    let mut push = |list: &mut Vec<Change>, change: Change, truncated: &mut bool| {
        if listed >= MAX_LISTED {
            *truncated = true;
        } else {
            listed += 1;
            list.push(change);
        }
    };
    let mut i = 0;
    while i < parts.len() {
        let record = parts[i];
        i += 1;
        if record.is_empty() {
            continue;
        }
        if let Some(header) = record.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.head" => result.branch = (value != "(detached)").then(|| value.to_string()),
                "branch.upstream" => result.upstream = Some(value.to_string()),
                "branch.ab" => (result.ahead, result.behind) = parse_ab(value),
                _ => {}
            }
            continue;
        }
        let kind = record.as_bytes()[0];
        match kind {
            b'?' => push(
                &mut result.unstaged,
                Change {
                    path: record[2..].into(),
                    orig_path: None,
                    kind: ChangeKind::Untracked,
                    added: None,
                    removed: None,
                    conflict_code: None,
                },
                &mut result.truncated,
            ),
            b'1' | b'2' => {
                // "1 XY sub mH mI mW hH hI path" / "2 XY sub mH mI mW hH hI Xscore path" + NUL + origPath
                let fields: Vec<&str> = record.split(' ').collect();
                let xy: Vec<char> = fields.get(1).unwrap_or(&"..").chars().collect();
                let skip = if kind == b'1' { 8 } else { 9 };
                let path = fields.get(skip..).map(|f| f.join(" ")).unwrap_or_default();
                let orig_path = if kind == b'2' {
                    let orig = parts.get(i).map(|p| p.to_string());
                    i += 1;
                    orig
                } else {
                    None
                };
                if xy[0] != '.' {
                    let lines = staged_lines.get(&path).copied().unwrap_or_default();
                    push(
                        &mut result.staged,
                        Change {
                            path: path.clone(),
                            orig_path,
                            kind: ChangeKind::of(xy[0]),
                            added: lines.0,
                            removed: lines.1,
                            conflict_code: None,
                        },
                        &mut result.truncated,
                    );
                }
                if xy.get(1).is_some_and(|c| *c != '.') {
                    let lines = unstaged_lines.get(&path).copied().unwrap_or_default();
                    push(
                        &mut result.unstaged,
                        Change {
                            path,
                            orig_path: None,
                            kind: ChangeKind::of(xy[1]),
                            added: lines.0,
                            removed: lines.1,
                            conflict_code: None,
                        },
                        &mut result.truncated,
                    );
                }
            }
            b'u' => {
                let fields: Vec<&str> = record.split(' ').collect();
                let path = fields.get(10..).map(|f| f.join(" ")).unwrap_or_default();
                let code = fields.get(1).map(|c| c.to_string());
                push(
                    &mut result.conflicts,
                    Change {
                        path,
                        orig_path: None,
                        kind: ChangeKind::Conflict,
                        added: None,
                        removed: None,
                        conflict_code: code,
                    },
                    &mut result.truncated,
                );
            }
            _ => {}
        }
    }
    Some(result)
}

/// Absolute `.git` directory (a worktree's own one, where its merge / rebase state lives).
pub(crate) fn git_dir(repo_root: &str) -> Option<PathBuf> {
    git(repo_root, &["rev-parse", "--absolute-git-dir"]).map(|s| PathBuf::from(s.trim()))
}

pub(crate) fn read_trimmed(path: &Path) -> String {
    std::fs::read_to_string(path).map(|t| t.trim().to_string()).unwrap_or_default()
}

/// Merge / rebase / cherry-pick / revert left half-way, read from the state files git keeps.
pub fn operation_in_progress(repo_root: &str) -> Option<(Operation, String)> {
    let dir = git_dir(repo_root)?;
    for rebase_dir in ["rebase-merge", "rebase-apply"] {
        let d = dir.join(rebase_dir);
        if !d.exists() {
            continue;
        }
        let head = read_trimmed(&d.join("head-name")).trim_start_matches("refs/heads/").to_string();
        let onto = read_trimmed(&d.join("onto"));
        let onto_name = if onto.is_empty() {
            String::new()
        } else {
            git(repo_root, &["name-rev", "--name-only", "--no-undefined", "--exclude=*/HEAD", &onto])
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| onto.chars().take(8).collect())
        };
        let (step, total) = (read_trimmed(&d.join("msgnum")), read_trimmed(&d.join("end")));
        let progress = if !step.is_empty() && !total.is_empty() { format!(" ({step}/{total})") } else { String::new() };
        let onto_part = if onto_name.is_empty() {
            String::new()
        } else {
            format!(" sur {}", onto_name.trim_start_matches("remotes/"))
        };
        return Some((
            Operation::Rebase,
            format!("Rebase de {}{onto_part}{progress}", if head.is_empty() { "HEAD" } else { &head }),
        ));
    }
    let first_line = |file: &str| read_trimmed(&dir.join(file)).lines().next().unwrap_or_default().to_string();
    if dir.join("MERGE_HEAD").exists() {
        let msg = first_line("MERGE_MSG");
        return Some((Operation::Merge, if msg.is_empty() { "Fusion en cours".into() } else { msg }));
    }
    if dir.join("CHERRY_PICK_HEAD").exists() {
        return Some((Operation::CherryPick, format!("Cherry-pick : {}", first_line("MERGE_MSG"))));
    }
    if dir.join("REVERT_HEAD").exists() {
        return Some((Operation::Revert, format!("Revert : {}", first_line("MERGE_MSG"))));
    }
    None
}

/// Repo-relative path → absolute path inside the repo; anything resolving outside it is refused.
pub fn inside_repo(repo_root: &str, repo_path: &str) -> GitResult<PathBuf> {
    let rel = Path::new(repo_path);
    if rel.is_absolute()
        || rel.as_os_str().is_empty()
        || rel.components().any(|c| matches!(c, Component::ParentDir | Component::Prefix(_) | Component::RootDir))
    {
        return Err("Chemin hors du dépôt".into());
    }
    Ok(Path::new(repo_root).join(rel))
}
