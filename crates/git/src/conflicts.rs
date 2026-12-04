//! A merge, rebase, cherry-pick or revert half-way: continuing or aborting it, and resolving its
//! conflicts (one side, or a resolution written to the file).

use super::*;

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
    let args: Vec<&str> = if operation == Operation::Merge {
        vec!["commit", "--no-edit"]
    } else {
        vec![operation.command(), "--continue"]
    };
    let out = run(repo_root, &args, &[], HOOK_TIMEOUT);
    if !out.ok {
        let conflicts = unmerged_paths(repo_root);
        if !conflicts.is_empty() {
            return Ok((
                format!("Étape suivante : {} à résoudre", plural(conflicts.len(), "conflit", "conflits")),
                true,
            ));
        }
        return Err(error_of(&out, &args));
    }
    let still = operation_in_progress(repo_root).is_some();
    Ok((
        if still {
            format!("{} : étape suivante", operation.label())
        } else {
            format!("{} terminé{e}", operation.label())
        },
        false,
    ))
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
