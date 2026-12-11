//! Git through its CLI: status, staging, commits, branches, remotes, stashes, merges and conflicts.
//! Every function blocks: call them from a background task.

pub mod ai;
pub mod blame;

use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub type GitResult<T> = Result<T, String>;

pub struct Output {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Never let git wait on a prompt nobody can answer: no terminal behind us, and an editor would
/// block forever (`merge --continue`, `commit` without -m…).
const NON_INTERACTIVE_ENV: [(&str, &str); 4] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_EDITOR", "true"),
    ("GIT_SEQUENCE_EDITOR", "true"),
    ("GIT_MERGE_AUTOEDIT", "no"),
];
/// Network operations get far longer than the local ones (slow remotes, big fetches, hooks).
const NETWORK_TIMEOUT: Duration = Duration::from_secs(180);
const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);
const HOOK_TIMEOUT: Duration = Duration::from_secs(120);
/// Above this many changed files the lists stop growing (a giant build dir committed by mistake).
const MAX_LISTED: usize = 2000;
const MAX_BLOB_BYTES: usize = 5 * 1024 * 1024;

pub fn run(cwd: &str, args: &[&str], env: &[(&str, &str)], timeout: Duration) -> Output {
    let mut command = Command::new("git");
    command
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .current_dir(cwd)
        .envs(NON_INTERACTIVE_ENV)
        .envs(env.iter().copied());
    exec(command, timeout, "git est introuvable")
}

/// Runs `command` without stdin, killed after `timeout`.
fn exec(mut command: Command, timeout: Duration, missing: &str) -> Output {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let Ok(child) = command.spawn() else {
        return Output { ok: false, stdout: String::new(), stderr: missing.into() };
    };
    // A watchdog kills git if it hangs (a remote that never answers).
    let pid = child.id();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if done_rx.recv_timeout(timeout).is_err() {
            kill_pid(pid);
        }
    });
    let output = child.wait_with_output();
    let _ = done_tx.send(());
    match output {
        Ok(o) => Output {
            ok: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Err(e) => Output { ok: false, stdout: String::new(), stderr: e.to_string() },
    }
}

#[cfg(unix)]
fn kill_pid(pid: u32) {
    // SAFETY: sending SIGKILL to a pid we spawned; at worst it already exited.
    unsafe {
        libc::kill(pid as i32, libc::SIGKILL);
    }
}

#[cfg(not(unix))]
fn kill_pid(pid: u32) {
    let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/F"]).output();
}

fn local(cwd: &str, args: &[&str]) -> Output {
    run(cwd, args, &[], LOCAL_TIMEOUT)
}

/// Stdout of a successful git call; None otherwise.
pub fn git(cwd: &str, args: &[&str]) -> Option<String> {
    let out = local(cwd, args);
    out.ok.then_some(out.stdout)
}

fn git_or_err(cwd: &str, args: &[&str]) -> GitResult<String> {
    let out = local(cwd, args);
    if out.ok { Ok(out.stdout) } else { Err(error_of(&out, args)) }
}

/// The useful part of a failed git command's output (hints and progress lines dropped).
pub fn error_of(out: &Output, args: &[&str]) -> String {
    let lines: Vec<&str> = out
        .stderr
        .lines()
        .chain(out.stdout.lines())
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("hint:"))
        .filter(|l| {
            let l = l.strip_prefix("remote: ").unwrap_or(l);
            !["Counting", "Compressing", "Enumerating", "Writing", "Total", "Delta"].iter().any(|p| l.starts_with(p))
        })
        .take(6)
        .collect();
    if lines.is_empty() { format!("git {} a échoué", args.first().unwrap_or(&"")) } else { lines.join("\n") }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n > 1 { many } else { one })
}

mod blob;
mod branches;
mod commit;
mod conflicts;
pub mod github;
mod merge;
mod remote;
mod stash;
mod status;

pub use blob::*;
pub use branches::*;
pub use commit::*;
pub use conflicts::*;
pub use merge::*;
pub use remote::*;
pub use stash::*;
pub use status::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_v2() {
        let output = "# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -1\n1 .M N... 100644 100644 100644 a b src/x.rs\n? new.txt\n";
        let info = parse_status(output);
        assert_eq!(
            info,
            BranchInfo {
                branch: Some("main".into()),
                upstream: Some("origin/main".into()),
                ahead: 2,
                behind: 1,
                changes: 2
            }
        );
        assert_eq!(parse_status("# branch.head (detached)\n").branch, None);
    }

    #[test]
    fn reads_numstat_and_refuses_escapes() {
        let counts = parse_numstat("3\t1\tsrc/a.rs\0-\t-\timg.png\0");
        assert_eq!(counts["src/a.rs"], (Some(3), Some(1)));
        assert_eq!(counts["img.png"], (None, None));
        assert!(inside_repo("/repo", "../etc/passwd").is_err());
        assert!(inside_repo("/repo", "src/main.rs").is_ok());
        assert!(valid_stash_ref("stash@{2}"));
        assert!(!valid_stash_ref("stash@{x}"));
    }

    /// A real repository, made in a temp folder: status, staging, commit, stash.
    #[test]
    fn works_on_a_real_repo() {
        let dir = std::env::temp_dir().join(format!("capitaine-git-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = dir.to_string_lossy().into_owned();
        let r = root.as_str();
        assert!(git(r, &["init", "-q", "-b", "main"]).is_some());
        git(r, &["config", "user.email", "test@example.com"]);
        git(r, &["config", "user.name", "Test"]);
        std::fs::write(dir.join("a.txt"), "un\n").unwrap();
        let s = status(r).unwrap();
        assert_eq!(s.unstaged.len(), 1);
        assert_eq!(s.unstaged[0].kind, ChangeKind::Untracked);
        stage(r, &["a.txt".into()]).unwrap();
        assert_eq!(status(r).unwrap().staged.len(), 1);
        assert!(commit(r, "premier commit", false, false).unwrap().starts_with("Commit "));
        std::fs::write(dir.join("a.txt"), "un\ndeux\n").unwrap();
        let s = status(r).unwrap();
        assert_eq!((s.unstaged[0].added, s.unstaged[0].removed), (Some(1), Some(0)));
        assert_eq!(read_side(r, &Side::Head("a.txt".into())), Blob::Text("un\n".into()));
        stash_push(r, "wip", false, &[]).unwrap();
        let list = stashes(r);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].message, "wip");
        assert!(status(r).unwrap().unstaged.is_empty());
        stash_apply(r, &list[0], true).unwrap();
        assert_eq!(status(r).unwrap().unstaged.len(), 1);
        create_branch(r, "feat/x", None).unwrap();
        assert!(branches(r).unwrap().iter().any(|b| b.name == "feat/x" && b.current));
        commit(r, "sur feat/x", true, false).unwrap();
        // feat/x into main, from feat/x: the merge switches to main first (nothing uncommitted).
        let preview = merge_preview(r, "feat/x", "main").unwrap();
        assert_eq!(preview, MergePreview { commits: 1, can_fast_forward: true });
        let outcome = merge_branch(r, "feat/x", "main", true).unwrap();
        assert!(!outcome.conflicts);
        let done = outcome.done.unwrap();
        assert_eq!((done.target.as_str(), done.source_is_local), ("main", true));
        assert_eq!(branch_info(r).unwrap().branch.as_deref(), Some("main"));
        assert_eq!(merge_preview(r, "feat/x", "main").unwrap().commits, 0);
        assert_eq!(delete_branch(r, "feat/x", true).unwrap(), "Branche feat/x supprimée");
        assert!(!branches(r).unwrap().iter().any(|b| b.name == "feat/x"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
