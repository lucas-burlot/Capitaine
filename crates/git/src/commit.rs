//! Staging, unstaging and committing.

use super::*;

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

pub(crate) fn unmerged_paths(repo_root: &str) -> Vec<String> {
    git(repo_root, &["diff", "--name-only", "--diff-filter=U", "-z"])
        .map(|s| s.split('\0').filter(|p| !p.is_empty()).map(String::from).collect())
        .unwrap_or_default()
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
        if out.stdout.contains("nothing to commit")
            || out.stdout.contains("nothing added to commit")
            || out.stdout.contains("no changes added to commit")
        {
            return Err("Rien à commiter".into());
        }
        return Err(error_of(&out, &args));
    }
    let summary = git(repo_root, &["log", "-1", "--format=%h %s"]).unwrap_or_default();
    Ok(format!("Commit {}", summary.trim()))
}
