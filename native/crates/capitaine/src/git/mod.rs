//! Git through its CLI: status, staging, commits, branches, remotes, stashes and conflicts.
//! Port of the Electron app's `git-repo.ts` and `git-actions.ts`. Every function blocks: call
//! them from a background task.

pub mod ai;
pub mod blame;
pub mod diff_view;
pub mod panel;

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
const NON_INTERACTIVE_ENV: [(&str, &str); 4] = [("GIT_TERMINAL_PROMPT", "0"), ("GIT_EDITOR", "true"), ("GIT_SEQUENCE_EDITOR", "true"), ("GIT_MERGE_AUTOEDIT", "no")];
/// Network operations get far longer than the local ones (slow remotes, big fetches, hooks).
const NETWORK_TIMEOUT: Duration = Duration::from_secs(180);
const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);
const HOOK_TIMEOUT: Duration = Duration::from_secs(120);
/// Above this many changed files the lists stop growing (a giant build dir committed by mistake).
const MAX_LISTED: usize = 2000;
const MAX_BLOB_BYTES: usize = 5 * 1024 * 1024;

pub fn run(cwd: &str, args: &[&str], env: &[(&str, &str)], timeout: Duration) -> Output {
    let mut command = Command::new("git");
    command.args(["-c", "core.quotepath=false"]).args(args).current_dir(cwd).envs(NON_INTERACTIVE_ENV).envs(env.iter().copied());
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let Ok(child) = command.spawn() else { return Output { ok: false, stdout: String::new(), stderr: "git est introuvable".into() } };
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
        Ok(o) => Output { ok: o.status.success(), stdout: String::from_utf8_lossy(&o.stdout).into_owned(), stderr: String::from_utf8_lossy(&o.stderr).into_owned() },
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

// ---- Summary for the sidebar --------------------------------------------------------------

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

fn parse_status(output: &str) -> BranchInfo {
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

fn parse_ab(ab: &str) -> (u32, u32) {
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

// ---- Full status for the panel ------------------------------------------------------------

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
    fn command(self) -> &'static str {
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

    fn feminine(self) -> bool {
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
fn parse_numstat(out: &str) -> std::collections::HashMap<String, (Option<u32>, Option<u32>)> {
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
    let stash_count = git(r, &["stash", "list", "--format=%gd"]).map(|s| s.lines().filter(|l| !l.is_empty()).count()).unwrap_or(0);
    let has_remote = git(r, &["remote"]).is_some_and(|s| !s.trim().is_empty());
    let mut result = RepoStatus { repo_root: root.clone(), stash_count, operation: operation_in_progress(r), has_remote, ..Default::default() };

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
            b'?' => push(&mut result.unstaged, Change { path: record[2..].into(), orig_path: None, kind: ChangeKind::Untracked, added: None, removed: None, conflict_code: None }, &mut result.truncated),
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
                    push(&mut result.staged, Change { path: path.clone(), orig_path, kind: ChangeKind::of(xy[0]), added: lines.0, removed: lines.1, conflict_code: None }, &mut result.truncated);
                }
                if xy.get(1).is_some_and(|c| *c != '.') {
                    let lines = unstaged_lines.get(&path).copied().unwrap_or_default();
                    push(&mut result.unstaged, Change { path, orig_path: None, kind: ChangeKind::of(xy[1]), added: lines.0, removed: lines.1, conflict_code: None }, &mut result.truncated);
                }
            }
            b'u' => {
                let fields: Vec<&str> = record.split(' ').collect();
                let path = fields.get(10..).map(|f| f.join(" ")).unwrap_or_default();
                let code = fields.get(1).map(|c| c.to_string());
                push(&mut result.conflicts, Change { path, orig_path: None, kind: ChangeKind::Conflict, added: None, removed: None, conflict_code: code }, &mut result.truncated);
            }
            _ => {}
        }
    }
    Some(result)
}

/// Absolute `.git` directory (a worktree's own one, where its merge / rebase state lives).
fn git_dir(repo_root: &str) -> Option<PathBuf> {
    git(repo_root, &["rev-parse", "--absolute-git-dir"]).map(|s| PathBuf::from(s.trim()))
}

fn read_trimmed(path: &Path) -> String {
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
            git(repo_root, &["name-rev", "--name-only", "--no-undefined", "--exclude=*/HEAD", &onto]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| onto.chars().take(8).collect())
        };
        let (step, total) = (read_trimmed(&d.join("msgnum")), read_trimmed(&d.join("end")));
        let progress = if !step.is_empty() && !total.is_empty() { format!(" ({step}/{total})") } else { String::new() };
        let onto_part = if onto_name.is_empty() { String::new() } else { format!(" sur {}", onto_name.trim_start_matches("remotes/")) };
        return Some((Operation::Rebase, format!("Rebase de {}{onto_part}{progress}", if head.is_empty() { "HEAD" } else { &head })));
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
    if rel.is_absolute() || rel.as_os_str().is_empty() || rel.components().any(|c| matches!(c, Component::ParentDir | Component::Prefix(_) | Component::RootDir)) {
        return Err("Chemin hors du dépôt".into());
    }
    Ok(Path::new(repo_root).join(rel))
}

// ---- Staging and commits ------------------------------------------------------------------

pub fn stage(repo_root: &str, paths: &[String]) -> GitResult<()> {
    if paths.is_empty() {
        return Ok(());
    }
    // -A also records deletions of the listed paths.
    let mut args = vec!["add", "-A", "--"];
    args.extend(paths.iter().map(String::as_str));
    git_or_err(repo_root, &args).map(|_| ())
}

pub fn unstage(repo_root: &str, paths: &[String]) -> GitResult<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut args = vec!["restore", "--staged", "--"];
    args.extend(paths.iter().map(String::as_str));
    if local(repo_root, &args).ok {
        return Ok(());
    }
    // Before the first commit there is no HEAD to restore from: drop the entries from the index instead.
    let mut args = vec!["rm", "--cached", "-r", "-q", "--"];
    args.extend(paths.iter().map(String::as_str));
    git_or_err(repo_root, &args).map(|_| ())
}

fn unmerged_paths(repo_root: &str) -> Vec<String> {
    git(repo_root, &["diff", "--name-only", "--diff-filter=U", "-z"]).map(|s| s.split('\0').filter(|p| !p.is_empty()).map(String::from).collect()).unwrap_or_default()
}

/// Commits what is staged; with `all`, stages every change first (VS Code's "smart commit").
pub fn commit(repo_root: &str, message: &str, all: bool, amend: bool) -> GitResult<String> {
    let message = message.replace("\r\n", "\n");
    let message = message.trim();
    if message.is_empty() {
        return Err("Le message de commit est vide".into());
    }
    let unresolved = unmerged_paths(repo_root);
    if !unresolved.is_empty() {
        return Err(format!("Il reste {} à résoudre", plural(unresolved.len(), "conflit", "conflits")));
    }
    if all {
        git_or_err(repo_root, &["add", "-A"])?;
    }
    let mut args = vec!["commit", "--cleanup=strip", "-m", message];
    if amend {
        args.push("--amend");
    }
    let out = run(repo_root, &args, &[], HOOK_TIMEOUT);
    if !out.ok {
        if out.stdout.contains("nothing to commit") || out.stdout.contains("nothing added to commit") || out.stdout.contains("no changes added to commit") {
            return Err("Rien à commiter".into());
        }
        return Err(error_of(&out, &args));
    }
    let summary = git(repo_root, &["log", "-1", "--format=%h %s"]).unwrap_or_default();
    Ok(format!("Commit {}", summary.trim()))
}

// ---- Remotes --------------------------------------------------------------------------------

/// ssh must not ask for a passphrase or a host-key confirmation: nobody can answer. ssh-agent keys
/// still work; a user-chosen ssh command is left alone.
fn network(repo_root: &str, args: &[&str]) -> Output {
    let custom = std::env::var_os("GIT_SSH_COMMAND").is_some() || std::env::var_os("GIT_SSH").is_some() || git(repo_root, &["config", "--get", "core.sshCommand"]).is_some_and(|s| !s.trim().is_empty());
    let env: &[(&str, &str)] = if custom { &[] } else { &[("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")] };
    run(repo_root, args, env, NETWORK_TIMEOUT)
}

fn config(repo_root: &str, key: &str) -> String {
    git(repo_root, &["config", "--get", key]).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Remote a new branch is published to: the configured push remote, else origin, else the only one.
fn push_remote(repo_root: &str, branch: &str) -> GitResult<String> {
    let configured = Some(config(repo_root, &format!("branch.{branch}.pushRemote"))).filter(|s| !s.is_empty()).unwrap_or_else(|| config(repo_root, "remote.pushDefault"));
    if !configured.is_empty() {
        return Ok(configured);
    }
    let remotes: Vec<String> = git_or_err(repo_root, &["remote"])?.lines().filter(|l| !l.is_empty()).map(String::from).collect();
    if remotes.is_empty() {
        return Err("Aucun dépôt distant configuré (git remote add origin <url>)".into());
    }
    Ok(if remotes.iter().any(|r| r == "origin") { "origin".into() } else { remotes[0].clone() })
}

pub fn push(repo_root: &str) -> GitResult<String> {
    let info = branch_info(repo_root).ok_or("Pas de dépôt git")?;
    let branch = info.branch.clone().ok_or("HEAD détachée : crée une branche avant de pousser")?;
    let remote = if info.upstream.is_none() { Some(push_remote(repo_root, &branch)?) } else { None };
    let args: Vec<&str> = match &remote {
        Some(remote) => vec!["push", "--set-upstream", remote, &branch],
        None => vec!["push"],
    };
    let out = network(repo_root, &args);
    if !out.ok {
        let text = format!("{}{}", out.stderr, out.stdout);
        if text.contains("non-fast-forward") || text.contains("fetch first") || text.contains("[rejected]") {
            return Err("La branche distante contient des commits que tu n’as pas : récupère-les (pull) avant de pousser.".into());
        }
        return Err(error_of(&out, &args));
    }
    if let Some(remote) = remote {
        return Ok(format!("Branche publiée sur {remote}/{branch}"));
    }
    if out.stderr.contains("Everything up-to-date") {
        return Ok("Rien à pousser : déjà à jour".into());
    }
    let upstream = info.upstream.unwrap_or_default();
    Ok(if info.ahead > 0 { format!("{} vers {upstream}", plural(info.ahead as usize, "commit poussé", "commits poussés")) } else { format!("Poussé vers {upstream}") })
}

/// `Ok((message, conflicts))`: the pull may stop on conflicts, which the status then lists.
pub fn pull(repo_root: &str) -> GitResult<(String, bool)> {
    let info = branch_info(repo_root).ok_or("Pas de dépôt git")?;
    if info.branch.is_none() {
        return Err("HEAD détachée : rien à récupérer".into());
    }
    let upstream = info.upstream.ok_or("Cette branche n’a pas encore de branche distante : pousse-la pour la publier")?;
    let before = git(repo_root, &["rev-parse", "HEAD"]).unwrap_or_default();
    let mut args = vec!["pull"];
    // Without a configured strategy, recent git refuses divergent branches: merge, like VS Code does.
    if config(repo_root, "pull.rebase").is_empty() {
        args.push("--no-rebase");
    }
    let out = network(repo_root, &args);
    if !out.ok {
        let conflicts = unmerged_paths(repo_root);
        if !conflicts.is_empty() {
            return Ok((format!("{} à résoudre", plural(conflicts.len(), "conflit", "conflits")), true));
        }
        return Err(error_of(&out, &args));
    }
    let after = git(repo_root, &["rev-parse", "HEAD"]).unwrap_or_default();
    if before.trim() == after.trim() {
        return Ok(("Déjà à jour".into(), false));
    }
    let range = format!("{}..{}", before.trim(), after.trim());
    let count: usize = git(repo_root, &["rev-list", "--count", &range]).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    Ok((format!("{} depuis {upstream}", plural(count, "commit récupéré", "commits récupérés")), false))
}

pub fn fetch(repo_root: &str) -> GitResult<String> {
    if git(repo_root, &["remote"]).is_none_or(|s| s.trim().is_empty()) {
        return Ok("Aucun dépôt distant".into());
    }
    let args = ["fetch", "--all", "--prune"];
    let out = network(repo_root, &args);
    if out.ok { Ok("Branches distantes à jour".into()) } else { Err(error_of(&out, &args)) }
}

// ---- Branches -------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// Short name: `main`, `origin/feature`.
    pub name: String,
    pub remote: bool,
    pub current: bool,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Seconds since the epoch, of the tip commit.
    pub updated_at: i64,
    pub subject: String,
}

/// Local branches, then remote ones not already tracked by a local branch; most recent first.
pub fn branches(repo_root: &str) -> GitResult<Vec<Branch>> {
    let format = ["%(refname)", "%(refname:short)", "%(upstream:short)", "%(upstream:track,nobracket)", "%(committerdate:unix)", "%(contents:subject)", "%(HEAD)"].join("%1f");
    let format_arg = format!("--format={format}");
    let out = git_or_err(repo_root, &["for-each-ref", "--sort=-committerdate", &format_arg, "refs/heads", "refs/remotes"])?;
    let mut list = Vec::new();
    for line in out.lines().filter(|l| !l.is_empty()) {
        let f: Vec<&str> = line.split('\x1f').collect();
        let get = |i: usize| f.get(i).copied().unwrap_or_default();
        let reference = get(0);
        // `origin/HEAD` is an alias of the remote's default branch, not a branch.
        if reference.starts_with("refs/remotes/") && reference.ends_with("/HEAD") {
            continue;
        }
        let track = get(3);
        let count = |word: &str| track.split(',').find_map(|p| p.trim().strip_prefix(word).map(|n| n.trim().parse().unwrap_or(0))).unwrap_or(0);
        list.push(Branch {
            name: get(1).into(),
            remote: reference.starts_with("refs/remotes/"),
            current: get(6) == "*",
            upstream: Some(get(2).to_string()).filter(|u| !u.is_empty()),
            ahead: count("ahead "),
            behind: count("behind "),
            updated_at: get(4).parse().unwrap_or(0),
            subject: get(5).into(),
        });
    }
    let tracked: std::collections::HashSet<String> = list.iter().filter(|b| !b.remote).filter_map(|b| b.upstream.clone()).collect();
    list.retain(|b| !b.remote || !tracked.contains(&b.name));
    Ok(list)
}

fn ref_exists(repo_root: &str, reference: &str) -> bool {
    local(repo_root, &["show-ref", "--verify", "--quiet", reference]).ok
}

pub fn switch_branch(repo_root: &str, name: &str) -> GitResult<String> {
    if name.is_empty() || name.starts_with('-') {
        return Err("Branche invalide".into());
    }
    if ref_exists(repo_root, &format!("refs/heads/{name}")) {
        git_or_err(repo_root, &["switch", name])?;
        return Ok(format!("Sur la branche {name}"));
    }
    if !ref_exists(repo_root, &format!("refs/remotes/{name}")) {
        return Err(format!("La branche {name} n’existe pas"));
    }
    // Remote branch: switch to the local branch tracking it, creating it the first time.
    let remotes: Vec<String> = git_or_err(repo_root, &["remote"])?.lines().map(String::from).collect();
    let remote = remotes.iter().filter(|r| name.starts_with(&format!("{r}/"))).max_by_key(|r| r.len());
    let local_name = remote.map(|r| &name[r.len() + 1..]).unwrap_or(name).to_string();
    if ref_exists(repo_root, &format!("refs/heads/{local_name}")) {
        git_or_err(repo_root, &["switch", &local_name])?;
        return Ok(format!("Sur la branche {local_name}"));
    }
    git_or_err(repo_root, &["switch", "--track", "-c", &local_name, name])?;
    Ok(format!("Branche {local_name} créée depuis {name}"))
}

pub fn create_branch(repo_root: &str, name: &str, from: Option<&str>) -> GitResult<String> {
    let branch = name.trim();
    if branch.is_empty() || branch.starts_with('-') || !local(repo_root, &["check-ref-format", "--branch", branch]).ok {
        return Err(format!("« {branch} » n’est pas un nom de branche valide"));
    }
    if ref_exists(repo_root, &format!("refs/heads/{branch}")) {
        return Err(format!("La branche {branch} existe déjà"));
    }
    let mut args = vec!["switch", "-c", branch];
    if let Some(from) = from {
        let commit = format!("{from}^{{commit}}");
        if from.starts_with('-') || !local(repo_root, &["rev-parse", "--verify", "--quiet", &commit]).ok {
            return Err(format!("Point de départ introuvable : {from}"));
        }
        // A branch made from a remote one shouldn't silently track it (pushing would go there).
        args.extend(["--no-track", from]);
    }
    git_or_err(repo_root, &args)?;
    Ok(match from {
        Some(from) => format!("Branche {branch} créée depuis {from}"),
        None => format!("Branche {branch} créée"),
    })
}

/// A commit-ish the user picked (a branch name), refused when it could pass as an option or doesn't exist.
fn check_revision(repo_root: &str, rev: &str) -> GitResult<()> {
    let commit = format!("{rev}^{{commit}}");
    if rev.is_empty() || rev.starts_with('-') || !local(repo_root, &["rev-parse", "--verify", "--quiet", &commit]).ok {
        return Err(format!("Branche introuvable : {rev}"));
    }
    Ok(())
}

fn is_ancestor(repo_root: &str, ancestor: &str, of: &str) -> bool {
    local(repo_root, &["merge-base", "--is-ancestor", ancestor, of]).ok
}

fn count_commits(repo_root: &str, range: &str) -> usize {
    git(repo_root, &["rev-list", "--count", range]).and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

/// What merging `source` into `target` would bring, for the confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MergePreview {
    /// Commits of `source` that `target` doesn't have yet (0: already merged).
    pub commits: usize,
    /// `target` is an ancestor of `source`: fast-forward would apply.
    pub can_fast_forward: bool,
}

pub fn merge_preview(repo_root: &str, source: &str, target: &str) -> GitResult<MergePreview> {
    check_revision(repo_root, source)?;
    check_revision(repo_root, target)?;
    Ok(MergePreview { commits: count_commits(repo_root, &format!("{target}..{source}")), can_fast_forward: is_ancestor(repo_root, target, source) })
}

/// A merge that went through, for what the panel proposes next (push the target, delete the source).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeDone {
    pub source: String,
    pub target: String,
    pub source_is_local: bool,
    /// The remote branch the source tracked, deleted along with it.
    pub source_upstream: Option<String>,
    pub deleted: bool,
}

pub struct MergeOutcome {
    pub message: String,
    pub conflicts: bool,
    pub done: Option<MergeDone>,
}

/// Merges `source` into the local branch `target`, switching to it first if needed (only from a
/// clean working tree). Stops on conflicts: the panel's operation banner takes over from there.
pub fn merge_branch(repo_root: &str, source: &str, target: &str, fast_forward: bool) -> GitResult<MergeOutcome> {
    check_revision(repo_root, source)?;
    if target.is_empty() || target.starts_with('-') || !ref_exists(repo_root, &format!("refs/heads/{target}")) {
        return Err(format!("La branche locale {target} n’existe pas"));
    }
    if source == target {
        return Err("Une branche ne peut pas être mergée dans elle-même".into());
    }
    if let Some((_, label)) = operation_in_progress(repo_root) {
        return Err(format!("Termine d’abord l’opération en cours : {label}"));
    }
    let current = branch_info(repo_root).and_then(|i| i.branch);
    if current.as_deref() != Some(target) {
        let changed = git_or_err(repo_root, &["status", "--porcelain", "--untracked-files=no"])?;
        if !changed.trim().is_empty() {
            return Err(format!("Commite ou stashe tes modifications avant de passer sur {target} pour le merge"));
        }
        git_or_err(repo_root, &["switch", target])?;
    }
    let commits = count_commits(repo_root, &format!("{target}..{source}"));
    if commits == 0 {
        return Ok(MergeOutcome { message: format!("Déjà à jour : {target} contient déjà {source}"), conflicts: false, done: None });
    }
    let fast_forward = fast_forward && is_ancestor(repo_root, target, source);
    let args = ["merge", if fast_forward { "--ff-only" } else { "--no-ff" }, "--no-edit", source];
    let out = run(repo_root, &args, &[], HOOK_TIMEOUT);
    if !out.ok {
        let conflicts = unmerged_paths(repo_root);
        if !conflicts.is_empty() {
            return Ok(MergeOutcome { message: format!("Merge de {source} : {} à résoudre", plural(conflicts.len(), "conflit", "conflits")), conflicts: true, done: None });
        }
        return Err(error_of(&out, &args));
    }
    let source_is_local = ref_exists(repo_root, &format!("refs/heads/{source}"));
    let upstream_spec = format!("{source}@{{upstream}}");
    let source_upstream = if source_is_local { git(repo_root, &["rev-parse", "--abbrev-ref", &upstream_spec]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) } else { None };
    Ok(MergeOutcome {
        message: format!("{source} mergée dans {target} ({}{})", plural(commits, "commit", "commits"), if fast_forward { ", avance rapide" } else { "" }),
        conflicts: false,
        done: Some(MergeDone { source: source.to_string(), target: target.to_string(), source_is_local, source_upstream, deleted: false }),
    })
}

/// Deletes a local branch already merged (git refuses otherwise), and its remote branch when
/// `also_remote`.
pub fn delete_branch(repo_root: &str, name: &str, also_remote: bool) -> GitResult<String> {
    if name.is_empty() || name.starts_with('-') || !ref_exists(repo_root, &format!("refs/heads/{name}")) {
        return Err(format!("La branche {name} n’existe pas"));
    }
    if branch_info(repo_root).and_then(|i| i.branch).as_deref() == Some(name) {
        return Err("Impossible de supprimer la branche sur laquelle tu es".into());
    }
    let remote = config(repo_root, &format!("branch.{name}.remote"));
    let merge_ref = config(repo_root, &format!("branch.{name}.merge"));
    let remote_branch = merge_ref.trim_start_matches("refs/heads/");
    let out = local(repo_root, &["branch", "-d", name]);
    if !out.ok {
        if out.stderr.contains("not fully merged") {
            return Err(format!("{name} a des commits qui ne sont pas encore mergés : elle n’a pas été supprimée"));
        }
        return Err(error_of(&out, &["branch"]));
    }
    if !also_remote || remote.is_empty() || remote == "." || remote_branch.is_empty() {
        return Ok(format!("Branche {name} supprimée"));
    }
    let args = ["push", remote.as_str(), "--delete", remote_branch];
    let pushed = network(repo_root, &args);
    if !pushed.ok {
        if pushed.stderr.contains("remote ref does not exist") {
            return Ok(format!("Branche {name} supprimée (elle n’existait plus sur {remote})"));
        }
        return Err(format!("Branche {name} supprimée en local, mais pas sur {remote} : {}", error_of(&pushed, &args)));
    }
    Ok(format!("Branche {name} supprimée, en local et sur {remote}"))
}

// ---- Conflicts and operations ----------------------------------------------------------------

/// Continues (or aborts) the merge / rebase / cherry-pick / revert in progress.
pub fn finish_operation(repo_root: &str, abort: bool) -> GitResult<(String, bool)> {
    let (operation, _) = operation_in_progress(repo_root).ok_or("Aucune fusion ni rebase en cours")?;
    let e = if operation.feminine() { "e" } else { "" };
    if abort {
        git_or_err(repo_root, &[operation.command(), "--abort"])?;
        return Ok((format!("{} annulé{e}", operation.label()), false));
    }
    let unresolved = unmerged_paths(repo_root);
    if !unresolved.is_empty() {
        return Err(format!("Il reste {} à résoudre", plural(unresolved.len(), "conflit", "conflits")));
    }
    // A merge is concluded by committing it, with the message git prepared.
    let args: Vec<&str> = if operation == Operation::Merge { vec!["commit", "--no-edit"] } else { vec![operation.command(), "--continue"] };
    let out = run(repo_root, &args, &[], HOOK_TIMEOUT);
    if !out.ok {
        let conflicts = unmerged_paths(repo_root);
        if !conflicts.is_empty() {
            return Ok((format!("Étape suivante : {} à résoudre", plural(conflicts.len(), "conflit", "conflits")), true));
        }
        return Err(error_of(&out, &args));
    }
    let still = operation_in_progress(repo_root).is_some();
    Ok((if still { format!("{} : étape suivante", operation.label()) } else { format!("{} terminé{e}", operation.label()) }, false))
}

/// Keeps one side of a conflict whole: "current" is HEAD (stage 2), "incoming" what's merged in (stage 3).
pub fn take_side(repo_root: &str, path: &str, incoming: bool) -> GitResult<()> {
    inside_repo(repo_root, path)?;
    let stages: Vec<String> = git_or_err(repo_root, &["ls-files", "-u", "-z", "--", path])?
        .split('\0')
        .filter(|e| !e.is_empty())
        .filter_map(|e| e.split(' ').nth(2).and_then(|s| s.split('\t').next()).map(String::from))
        .collect();
    let stage = if incoming { "3" } else { "2" };
    if !stages.iter().any(|s| s == stage) {
        // That side deleted the file: keeping it means deleting it.
        git_or_err(repo_root, &["rm", "-q", "--", path])?;
        return Ok(());
    }
    git_or_err(repo_root, &["checkout", if incoming { "--theirs" } else { "--ours" }, "--", path])?;
    git_or_err(repo_root, &["add", "--", path]).map(|_| ())
}

pub fn write_resolution(repo_root: &str, path: &str, content: &str) -> GitResult<()> {
    std::fs::write(inside_repo(repo_root, path)?, content).map_err(|e| e.to_string())?;
    git_or_err(repo_root, &["add", "--", path]).map(|_| ())
}

// ---- Stashes ----------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    /// `stash@{n}`
    pub reference: String,
    pub hash: String,
    pub created_at: i64,
    pub branch: Option<String>,
    pub message: String,
}

fn valid_stash_ref(reference: &str) -> bool {
    reference.strip_prefix("stash@{").and_then(|r| r.strip_suffix('}')).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub fn stashes(repo_root: &str) -> Vec<Stash> {
    let Some(out) = git(repo_root, &["stash", "list", "--format=%gd%x1f%H%x1f%ct%x1f%gs%x1e"]) else { return Vec::new() };
    out.split('\x1e')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|record| {
            let f: Vec<&str> = record.split('\x1f').collect();
            let subject = f.get(3).copied().unwrap_or_default();
            // Subjects look like "WIP on main: 1a2b3c msg" or "On main: msg".
            let parsed = subject.strip_prefix("WIP on ").or_else(|| subject.strip_prefix("On ")).and_then(|r| r.split_once(": "));
            Stash {
                reference: f.first().copied().unwrap_or_default().into(),
                hash: f.get(1).copied().unwrap_or_default().into(),
                created_at: f.get(2).and_then(|t| t.parse().ok()).unwrap_or(0),
                branch: parsed.map(|(b, _)| b.to_string()),
                message: parsed.map(|(_, m)| m.to_string()).unwrap_or_else(|| subject.to_string()),
            }
        })
        .collect()
}

pub fn stash_push(repo_root: &str, message: &str, include_untracked: bool, paths: &[String]) -> GitResult<String> {
    if !unmerged_paths(repo_root).is_empty() {
        return Err("Résous les conflits avant de stasher".into());
    }
    let mut args = vec!["stash", "push"];
    if include_untracked {
        args.push("--include-untracked");
    }
    let message = message.trim();
    if !message.is_empty() {
        args.extend(["-m", message]);
    }
    for path in paths {
        inside_repo(repo_root, path)?;
    }
    if !paths.is_empty() {
        args.push("--");
        args.extend(paths.iter().map(String::as_str));
    }
    let tip = || git(repo_root, &["rev-parse", "--verify", "--quiet", "refs/stash"]).unwrap_or_default();
    let before = tip();
    let out = local(repo_root, &args);
    if !out.ok {
        return Err(error_of(&out, &args));
    }
    // git exits 0 when there was nothing to save (in the user's language): look at the stash itself.
    if tip() == before {
        return Err("Rien à stasher".into());
    }
    Ok(if message.is_empty() { "Stash créé".into() } else { format!("Stash créé : {message}") })
}

/// `stash@{n}` indexes shift whenever a stash is added or dropped: act only if the ref still
/// points at the stash the user clicked.
fn check_stash(repo_root: &str, stash: &Stash) -> GitResult<()> {
    if !valid_stash_ref(&stash.reference) {
        return Err("Stash invalide".into());
    }
    let current = git(repo_root, &["rev-parse", "--verify", "--quiet", &stash.reference]).unwrap_or_default();
    if current.trim() != stash.hash {
        return Err("La liste des stash a changé entre-temps : réessaie".into());
    }
    Ok(())
}

/// Applies a stash onto the working tree; `drop` also removes it (pop) when it applied cleanly.
pub fn stash_apply(repo_root: &str, stash: &Stash, drop: bool) -> GitResult<(String, bool)> {
    check_stash(repo_root, stash)?;
    let args = ["stash", if drop { "pop" } else { "apply" }, &stash.reference];
    let out = local(repo_root, &args);
    if !out.ok {
        let conflicts = unmerged_paths(repo_root);
        if !conflicts.is_empty() {
            let kept = if drop { " (il est conservé)" } else { "" };
            return Ok((format!("Stash appliqué avec {} à résoudre{kept}", plural(conflicts.len(), "conflit", "conflits")), true));
        }
        return Err(error_of(&out, &args));
    }
    Ok((if drop { "Stash appliqué et supprimé".into() } else { "Stash appliqué (toujours dans la liste)".into() }, false))
}

pub fn stash_drop(repo_root: &str, stash: &Stash) -> GitResult<String> {
    check_stash(repo_root, stash)?;
    git_or_err(repo_root, &["stash", "drop", &stash.reference])?;
    Ok(format!("Stash supprimé ({})", &stash.hash[..stash.hash.len().min(7)]))
}

// ---- File contents for diffs ---------------------------------------------------------------

/// Where one side of a diff comes from. Paths are repo-relative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Side {
    Worktree(String),
    Head(String),
    Index(String),
    /// A stash's base, its changes, or its untracked files.
    Stash { reference: String, part: StashPart, path: String },
    /// An AI conflict resolution, held in memory until accepted.
    Text(String),
    /// Nothing (a file that is new or deleted on that side).
    Empty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StashPart {
    Base,
    Changes,
    Untracked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blob {
    Text(String),
    Missing,
    Binary,
}

fn blob_of(bytes: &[u8]) -> Blob {
    if bytes.len() > MAX_BLOB_BYTES || bytes[..bytes.len().min(8000)].contains(&0) {
        return Blob::Binary;
    }
    Blob::Text(String::from_utf8_lossy(bytes).into_owned())
}

pub fn read_side(repo_root: &str, side: &Side) -> Blob {
    let (rev, path) = match side {
        Side::Text(text) => return Blob::Text(text.clone()),
        Side::Empty => return Blob::Missing,
        Side::Worktree(path) => {
            let Ok(abs) = inside_repo(repo_root, path) else { return Blob::Missing };
            return match std::fs::read(abs) {
                Ok(bytes) => blob_of(&bytes),
                Err(_) => Blob::Missing,
            };
        }
        Side::Head(path) => ("HEAD".to_string(), path),
        Side::Index(path) => (String::new(), path),
        Side::Stash { reference, part, path } => {
            if !valid_stash_ref(reference) {
                return Blob::Missing;
            }
            let rev = match part {
                StashPart::Base => format!("{reference}^1"),
                StashPart::Changes => reference.clone(),
                StashPart::Untracked => format!("{reference}^3"),
            };
            (rev, path)
        }
    };
    // The path is part of a single "<rev>:<path>" argument, never an option.
    let spec = format!("{rev}:{path}");
    let mut command = Command::new("git");
    command.args(["-c", "core.quotepath=false", "show", &spec]).current_dir(repo_root).envs(NON_INTERACTIVE_ENV);
    match command.output() {
        Ok(o) if o.status.success() => blob_of(&o.stdout),
        _ => Blob::Missing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_v2() {
        let output = "# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -1\n1 .M N... 100644 100644 100644 a b src/x.rs\n? new.txt\n";
        let info = parse_status(output);
        assert_eq!(info, BranchInfo { branch: Some("main".into()), upstream: Some("origin/main".into()), ahead: 2, behind: 1, changes: 2 });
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
