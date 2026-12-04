//! Stashes: listing, saving (all, or some paths), applying and dropping them.

use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    /// `stash@{n}`
    pub reference: String,
    pub hash: String,
    pub created_at: i64,
    pub branch: Option<String>,
    pub message: String,
}

pub(crate) fn valid_stash_ref(reference: &str) -> bool {
    reference
        .strip_prefix("stash@{")
        .and_then(|r| r.strip_suffix('}'))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub fn stashes(repo_root: &str) -> Vec<Stash> {
    let Some(out) = git(repo_root, &["stash", "list", "--format=%gd%x1f%H%x1f%ct%x1f%gs%x1e"]) else {
        return Vec::new();
    };
    out.split('\x1e')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|record| {
            let f: Vec<&str> = record.split('\x1f').collect();
            let subject = f.get(3).copied().unwrap_or_default();
            // Subjects look like "WIP on main: 1a2b3c msg" or "On main: msg".
            let parsed = subject
                .strip_prefix("WIP on ")
                .or_else(|| subject.strip_prefix("On "))
                .and_then(|r| r.split_once(": "));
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
pub(crate) fn check_stash(repo_root: &str, stash: &Stash) -> GitResult<()> {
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
            return Ok((
                format!("Stash appliqué avec {} à résoudre{kept}", plural(conflicts.len(), "conflit", "conflits")),
                true,
            ));
        }
        return Err(error_of(&out, &args));
    }
    Ok((
        if drop { "Stash appliqué et supprimé".into() } else { "Stash appliqué (toujours dans la liste)".into() },
        false,
    ))
}

pub fn stash_drop(repo_root: &str, stash: &Stash) -> GitResult<String> {
    check_stash(repo_root, stash)?;
    git_or_err(repo_root, &["stash", "drop", &stash.reference])?;
    Ok(format!("Stash supprimé ({})", &stash.hash[..stash.hash.len().min(7)]))
}
