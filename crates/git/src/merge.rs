//! Merging a branch into another: what it would bring, the merge itself, and deleting the merged
//! branch afterwards.

use super::*;

/// A commit-ish the user picked (a branch name), refused when it could pass as an option or doesn't exist.
pub(crate) fn check_revision(repo_root: &str, rev: &str) -> GitResult<()> {
    let commit = format!("{rev}^{{commit}}");
    if rev.is_empty() || rev.starts_with('-') || !local(repo_root, &["rev-parse", "--verify", "--quiet", &commit]).ok {
        return Err(format!("Branche introuvable : {rev}"));
    }
    Ok(())
}

pub(crate) fn is_ancestor(repo_root: &str, ancestor: &str, of: &str) -> bool {
    local(repo_root, &["merge-base", "--is-ancestor", ancestor, of]).ok
}

pub(crate) fn count_commits(repo_root: &str, range: &str) -> usize {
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
    Ok(MergePreview {
        commits: count_commits(repo_root, &format!("{target}..{source}")),
        can_fast_forward: is_ancestor(repo_root, target, source),
    })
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
        return Ok(MergeOutcome {
            message: format!("Déjà à jour : {target} contient déjà {source}"),
            conflicts: false,
            done: None,
        });
    }
    let fast_forward = fast_forward && is_ancestor(repo_root, target, source);
    let args = ["merge", if fast_forward { "--ff-only" } else { "--no-ff" }, "--no-edit", source];
    let out = run(repo_root, &args, &[], HOOK_TIMEOUT);
    if !out.ok {
        let conflicts = unmerged_paths(repo_root);
        if !conflicts.is_empty() {
            return Ok(MergeOutcome {
                message: format!("Merge de {source} : {} à résoudre", plural(conflicts.len(), "conflit", "conflits")),
                conflicts: true,
                done: None,
            });
        }
        return Err(error_of(&out, &args));
    }
    let source_is_local = ref_exists(repo_root, &format!("refs/heads/{source}"));
    let upstream_spec = format!("{source}@{{upstream}}");
    let source_upstream = if source_is_local {
        git(repo_root, &["rev-parse", "--abbrev-ref", &upstream_spec])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    Ok(MergeOutcome {
        message: format!(
            "{source} mergée dans {target} ({}{})",
            plural(commits, "commit", "commits"),
            if fast_forward { ", avance rapide" } else { "" }
        ),
        conflicts: false,
        done: Some(MergeDone {
            source: source.to_string(),
            target: target.to_string(),
            source_is_local,
            source_upstream,
            deleted: false,
        }),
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
