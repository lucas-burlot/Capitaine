//! Isolated copies of a project: a git worktree per agent that asked for one, on its own branch,
//! so several agents can change the same repository without stepping on each other.
//!
//! They live in the data folder, `worktrees/<project id>/<slug>`, on the branch `capitaine/<slug>`.

use std::path::{Path, PathBuf};
use std::time::Duration;

const GIT_TIMEOUT: Duration = Duration::from_secs(60);

/// Where the project's isolated copies go.
pub fn root(project_id: &str) -> PathBuf {
    store::paths::data_dir().join("worktrees").join(project_id)
}

/// Whether `cwd` is one of the project's isolated copies (by its path: no disk access, it's asked on
/// every frame).
pub fn is_worktree_of(cwd: &str, project_id: &str) -> bool {
    Path::new(cwd).parent() == Some(root(project_id).as_path())
}

/// The branch an isolated copy works on, from its folder.
pub fn branch_of(cwd: &str) -> Option<String> {
    Path::new(cwd).file_name().map(|n| format!("capitaine/{}", n.to_string_lossy()))
}

/// A folder and branch name from the task: lowercase ASCII words joined by dashes, then a short
/// suffix so two copies of the same task don't collide.
pub fn slug(task: &str) -> String {
    let mut words = String::new();
    for c in task.chars().flat_map(fold_accent) {
        if c.is_ascii_alphanumeric() {
            words.push(c.to_ascii_lowercase());
        } else if !words.ends_with('-') && !words.is_empty() {
            words.push('-');
        }
        if words.len() >= 32 {
            break;
        }
    }
    let words = words.trim_matches('-');
    let suffix: String = uuid::Uuid::new_v4().simple().to_string().chars().take(4).collect();
    if words.is_empty() { format!("agent-{suffix}") } else { format!("{words}-{suffix}") }
}

fn fold_accent(c: char) -> Vec<char> {
    let plain = match c {
        'à' | 'â' | 'ä' | 'á' => 'a',
        'ç' => 'c',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'î' | 'ï' | 'í' => 'i',
        'ô' | 'ö' | 'ó' => 'o',
        'ù' | 'û' | 'ü' | 'ú' => 'u',
        'ÿ' => 'y',
        'À' | 'Â' | 'Ä' => 'a',
        'Ç' => 'c',
        'É' | 'È' | 'Ê' | 'Ë' => 'e',
        'Î' | 'Ï' => 'i',
        'Ô' | 'Ö' => 'o',
        'Ù' | 'Û' | 'Ü' => 'u',
        'œ' | 'Œ' => return vec!['o', 'e'],
        'æ' | 'Æ' => return vec!['a', 'e'],
        other => other,
    };
    vec![plain]
}

/// Makes an isolated copy of the project at its current commit; returns its folder.
pub fn create(project_path: &str, project_id: &str, task: &str) -> Result<PathBuf, String> {
    let slug = slug(task);
    let root = root(project_id);
    std::fs::create_dir_all(&root).map_err(|e| format!("dossier des copies : {e}"))?;
    let path = root.join(&slug);
    let target = path.to_string_lossy().into_owned();
    let branch = format!("capitaine/{slug}");
    let args = ["worktree", "add", "-b", branch.as_str(), target.as_str(), "HEAD"];
    let out = git::run(project_path, &args, &[], GIT_TIMEOUT);
    if !out.ok {
        return Err(git::error_of(&out, &args));
    }
    Ok(path)
}

/// Removes an isolated copy (git refuses while it holds changes not committed); its branch stays.
pub fn remove(project_path: &str, worktree: &str) -> Result<(), String> {
    let args = ["worktree", "remove", worktree];
    let out = git::run(project_path, &args, &[], GIT_TIMEOUT);
    if out.ok { Ok(()) } else { Err(git::error_of(&out, &args)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_folder_and_branch_safe() {
        let s = slug("Corriger le /clear du chat, vite !");
        assert!(s.starts_with("corriger-le-clear-du-chat-vite-"), "{s}");
        assert!(s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        assert!(slug("Thème à réécrire").starts_with("theme-a-reecrire-"));
        assert!(slug("???").starts_with("agent-"));
    }

    #[test]
    fn makes_and_recognises_copies() {
        let dir = std::env::temp_dir().join(format!("capitaine-worktree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let repo = dir.to_string_lossy().into_owned();
        let sh = |args: &[&str]| assert!(git::run(&repo, args, &[], GIT_TIMEOUT).ok, "{args:?}");
        sh(&["init", "-q", "-b", "main"]);
        sh(&["-c", "user.email=a@b.c", "-c", "user.name=T", "commit", "-q", "--allow-empty", "-m", "init"]);
        // SAFETY: tests of this module only; the data folder is read when a copy is made.
        unsafe { std::env::set_var("CAPITAINE_DATA_DIR", dir.join("data")) };
        let copy = create(&repo, "p1", "Une tâche").expect("copie");
        let copy = copy.to_string_lossy().into_owned();
        assert!(is_worktree_of(&copy, "p1"));
        assert!(!is_worktree_of(&copy, "p2"));
        assert!(!is_worktree_of(&repo, "p1"));
        assert!(branch_of(&copy).unwrap().starts_with("capitaine/une-tache-"));
        remove(&repo, &copy).expect("suppression");
        assert!(!Path::new(&copy).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
