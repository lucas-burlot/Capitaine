//! Remotes: push, pull and fetch, without prompts nobody could answer.

use super::*;

/// ssh must not ask for a passphrase or a host-key confirmation: nobody can answer. ssh-agent keys
/// still work; a user-chosen ssh command is left alone.
pub(crate) fn network(repo_root: &str, args: &[&str]) -> Output {
    run(repo_root, args, batch_ssh(repo_root), NETWORK_TIMEOUT)
}

pub(crate) fn batch_ssh(repo_root: &str) -> &'static [(&'static str, &'static str)] {
    let custom = std::env::var_os("GIT_SSH_COMMAND").is_some()
        || std::env::var_os("GIT_SSH").is_some()
        || git(repo_root, &["config", "--get", "core.sshCommand"]).is_some_and(|s| !s.trim().is_empty());
    if custom { &[] } else { &[("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")] }
}

pub(crate) fn config(repo_root: &str, key: &str) -> String {
    git(repo_root, &["config", "--get", key]).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Remote a new branch is published to: the configured push remote, else origin, else the only one.
pub(crate) fn push_remote(repo_root: &str, branch: &str) -> GitResult<String> {
    let configured = Some(config(repo_root, &format!("branch.{branch}.pushRemote")))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| config(repo_root, "remote.pushDefault"));
    if !configured.is_empty() {
        return Ok(configured);
    }
    let remotes: Vec<String> =
        git_or_err(repo_root, &["remote"])?.lines().filter(|l| !l.is_empty()).map(String::from).collect();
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
            return Err(
                "La branche distante contient des commits que tu n’as pas : récupère-les (pull) avant de pousser."
                    .into(),
            );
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
    Ok(if info.ahead > 0 {
        format!("{} vers {upstream}", plural(info.ahead as usize, "commit poussé", "commits poussés"))
    } else {
        format!("Poussé vers {upstream}")
    })
}

/// `Ok((message, conflicts))`: the pull may stop on conflicts, which the status then lists.
pub fn pull(repo_root: &str) -> GitResult<(String, bool)> {
    let info = branch_info(repo_root).ok_or("Pas de dépôt git")?;
    if info.branch.is_none() {
        return Err("HEAD détachée : rien à récupérer".into());
    }
    let upstream =
        info.upstream.ok_or("Cette branche n’a pas encore de branche distante : pousse-la pour la publier")?;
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
    let count: usize =
        git(repo_root, &["rev-list", "--count", &range]).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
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
