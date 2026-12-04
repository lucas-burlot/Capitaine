//! Branches: the list (local, then remote ones not tracked yet), switching and creating.

use super::*;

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
    let format = [
        "%(refname)",
        "%(refname:short)",
        "%(upstream:short)",
        "%(upstream:track,nobracket)",
        "%(committerdate:unix)",
        "%(contents:subject)",
        "%(HEAD)",
    ]
    .join("%1f");
    let format_arg = format!("--format={format}");
    let out =
        git_or_err(repo_root, &["for-each-ref", "--sort=-committerdate", &format_arg, "refs/heads", "refs/remotes"])?;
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
        let count = |word: &str| {
            track
                .split(',')
                .find_map(|p| p.trim().strip_prefix(word).map(|n| n.trim().parse().unwrap_or(0)))
                .unwrap_or(0)
        };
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
    let tracked: std::collections::HashSet<String> =
        list.iter().filter(|b| !b.remote).filter_map(|b| b.upstream.clone()).collect();
    list.retain(|b| !b.remote || !tracked.contains(&b.name));
    Ok(list)
}

pub(crate) fn ref_exists(repo_root: &str, reference: &str) -> bool {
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
