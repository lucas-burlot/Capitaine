//! The Git panel's AI helpers: a commit message, a conflict resolution. One-shot calls through the
//! Claude Code CLI (`claude -p`), with the user's own login: tools, MCP servers, hooks and CLAUDE.md
//! are off, the model only reads what the prompt hands it.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::{GitResult, git, inside_repo, operation_in_progress};

const MODEL: &str = "sonnet";
const MAX_DIFF_CHARS: usize = 60_000;
const MAX_FILE_DIFF_CHARS: usize = 8_000;
const LOCKFILES: [&str; 11] = [
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "bun.lock",
    "Cargo.lock",
    "poetry.lock",
    "composer.lock",
    "Gemfile.lock",
    "go.sum",
    "uv.lock",
];

/// Sends one prompt, returns the model's text answer.
pub fn ask_claude(prompt: &str, system: &str, cwd: &str, timeout: Duration) -> GitResult<String> {
    let claude = agents::cli::resolve_claude()
        .ok_or("Claude Code est introuvable. Installe-le (https://claude.com/claude-code) puis réessaie.")?;
    let base = [
        "-p",
        "--model",
        MODEL,
        "--output-format",
        "text",
        "--tools",
        "",
        "--strict-mcp-config",
        "--no-session-persistence",
        "--system-prompt",
        system,
    ];
    let attempt = |safe: bool| -> GitResult<String> {
        let mut command = Command::new(&claude.program);
        if safe {
            command.arg("--safe-mode");
        }
        command
            .args(base)
            .current_dir(cwd)
            .env_clear()
            .envs(claude.env.iter().cloned())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|e| format!("Impossible de lancer Claude Code : {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(prompt.as_bytes());
        }
        let pid = child.id();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            if rx.recv_timeout(timeout).is_err() {
                #[cfg(unix)]
                // SAFETY: SIGKILL to the process we spawned.
                unsafe {
                    libc::kill(pid as i32, libc::SIGKILL);
                }
            }
        });
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        let _ = tx.send(());
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if output.status.success() && !stdout.trim().is_empty() {
            return Ok(stdout);
        }
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let text = if stderr.trim().is_empty() { stdout } else { stderr };
        Err(if text.trim().is_empty() {
            format!("Claude n’a pas répondu en {} s", timeout.as_secs())
        } else {
            text.trim().to_string()
        })
    };
    let result = match attempt(true) {
        // Older Claude Code without --safe-mode: same call, customizations left on.
        Err(e) if e.to_lowercase().contains("unknown option") && e.contains("safe-mode") => attempt(false),
        other => other,
    };
    result.map_err(|message| {
        let lower = message.to_lowercase();
        if ["not logged in", "please run /login", "invalid api key", "authentication", "oauth token"]
            .iter()
            .any(|p| lower.contains(p))
        {
            "Claude Code n’est pas connecté : lance `claude` dans un terminal pour te connecter.".to_string()
        } else if lower.contains("usage limit") || lower.contains("rate limit") {
            "Limite d’utilisation de Claude atteinte : réessaie plus tard.".to_string()
        } else {
            message.lines().take(4).collect::<Vec<_>>().join("\n")
        }
    })
}

fn bound_diff(diff: &str) -> String {
    let files: Vec<&str> = diff.split("\ndiff --git ").collect();
    let mut out = String::new();
    for (i, file) in files.iter().enumerate() {
        let file = if i == 0 { file.to_string() } else { format!("diff --git {file}") };
        let path = file.lines().next().and_then(|l| l.split(" b/").nth(1)).unwrap_or_default();
        let name = path.rsplit('/').next().unwrap_or_default();
        let mut chunk = if LOCKFILES.contains(&name) {
            format!("{}\n(lockfile mis à jour, contenu omis)\n", file.lines().next().unwrap_or_default())
        } else {
            format!("{file}\n")
        };
        if chunk.len() > MAX_FILE_DIFF_CHARS {
            let mut cut = MAX_FILE_DIFF_CHARS;
            while !chunk.is_char_boundary(cut) {
                cut -= 1;
            }
            chunk = format!("{}\n… (diff de ce fichier tronqué)\n", &chunk[..cut]);
        }
        if out.len() + chunk.len() > MAX_DIFF_CHARS {
            out.push_str(&format!("\n… ({} autre(s) fichier(s) non montré(s))\n", files.len() - i));
            break;
        }
        out.push_str(&chunk);
    }
    out
}

fn untracked_preview(repo_root: &str) -> String {
    let paths: Vec<String> = git(repo_root, &["ls-files", "--others", "--exclude-standard", "-z"])
        .map(|s| s.split('\0').filter(|p| !p.is_empty()).map(String::from).collect())
        .unwrap_or_default();
    let mut out = String::new();
    for path in paths.iter().take(30) {
        let body = inside_repo(repo_root, path)
            .ok()
            .and_then(|abs| std::fs::read(abs).ok())
            .filter(|b| b.len() < 200_000)
            .map(|b| {
                if b.contains(&0) {
                    "(binaire)".to_string()
                } else {
                    String::from_utf8_lossy(&b).chars().take(3000).collect()
                }
            })
            .unwrap_or_default();
        out.push_str(&format!("\n--- nouveau fichier : {path}\n{body}\n"));
        if out.len() > 20_000 {
            break;
        }
    }
    if paths.len() > 30 {
        out.push_str(&format!("\n… et {} autre(s) nouveau(x) fichier(s)\n", paths.len() - 30));
    }
    out
}

const COMMIT_SYSTEM: &str = "You write git commit messages. Output ONLY the commit message: a subject line, optionally followed by a blank line and a short body. No code fences, no quotes, no preamble, no explanation of your choices.";

/// A commit message for what is staged (or for every change when `all`), in the repo's own style.
pub fn commit_message(repo_root: &str, all: bool) -> GitResult<String> {
    let has_head = git(repo_root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_some();
    let mut diff_args = vec!["diff", "--no-color", "--no-ext-diff", "--find-renames"];
    if all {
        if has_head {
            diff_args.push("HEAD");
        }
    } else {
        diff_args.push("--cached");
    }
    let diff = git(repo_root, &diff_args).unwrap_or_default();
    let mut stat_args = diff_args.clone();
    stat_args.push("--stat=120");
    let diff_stat = git(repo_root, &stat_args).unwrap_or_default();
    let recent =
        if has_head { git(repo_root, &["log", "-n", "20", "--format=%s"]).unwrap_or_default() } else { String::new() };
    let branch = git(repo_root, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default();
    let untracked = if all { untracked_preview(repo_root) } else { String::new() };
    if diff.trim().is_empty() && untracked.trim().is_empty() {
        return Err(if all {
            "Aucun changement à décrire".into()
        } else {
            "Aucun fichier indexé à décrire".into()
        });
    }
    let recent = recent.trim();
    let convention = if recent.is_empty() {
        "- There is no history yet: use the Conventional Commits format, in English."
    } else {
        "- Match the conventions of the recent commits listed below: same format (e.g. Conventional Commits `type(scope): …` if they use it), same language, same casing, similar scopes."
    };
    let mut prompt = format!(
        "Write the commit message for the change below.\n\nRules:\n{convention}\n- Subject line: at most 72 characters, imperative mood, says what the change does for the project (not a file list). No trailing period.\n- Add a body only when the subject cannot carry the \"why\" alone: a few short lines, wrapped at 72 characters.\n- Never invent facts that the diff does not show.\n\nBranch: {}\n",
        branch.trim()
    );
    if !recent.is_empty() {
        prompt.push_str(&format!("\nRecent commit subjects (newest first):\n{recent}\n"));
    }
    prompt.push_str(&format!("\nFiles changed:\n{}\n\nDiff:\n{}", diff_stat.trim(), bound_diff(&diff)));
    if !untracked.is_empty() {
        prompt.push_str(&format!("\nNew files (untracked, will be added):\n{untracked}"));
    }
    let answer = ask_claude(&prompt, COMMIT_SYSTEM, repo_root, Duration::from_secs(120))?;
    Ok(clean_commit_message(&answer))
}

fn clean_commit_message(answer: &str) -> String {
    let mut text = answer.trim().to_string();
    if text.starts_with("```") && text.ends_with("```") {
        text = text.lines().skip(1).collect::<Vec<_>>().join("\n").trim_end_matches('`').trim().to_string();
    }
    for prefix in ["commit message:", "message de commit :", "message de commit:"] {
        if text.to_lowercase().starts_with(prefix) {
            text = text[prefix.len()..].trim().to_string();
        }
    }
    let quoted = text.len() >= 2 && ["\"", "'", "`"].iter().any(|q| text.starts_with(q) && text.ends_with(q));
    if quoted {
        text = text[1..text.len() - 1].trim().to_string();
    }
    text
}

const RESOLVE_SYSTEM: &str = "You resolve git merge conflicts.\nYou receive one file containing conflict markers, and context on both sides.\nProduce the complete resolved file: keep the intent of both sides whenever they are compatible, and remove every conflict marker.\nChange nothing outside the conflicted regions.\nAnswer in exactly this format and nothing else:\n<explanation>One or two sentences, in French, on what you kept from each side.</explanation>\n<resolved>\n…the whole resolved file…\n</resolved>";

fn has_marker(text: &str, marker: char) -> bool {
    let start: String = std::iter::repeat_n(marker, 7).collect();
    text.lines().any(|l| l == start || l.starts_with(&format!("{start} ")))
}

/// Claude's proposal for one conflicted file: (content, explanation), reviewed before it's applied.
pub fn resolve_conflict(repo_root: &str, path: &str) -> GitResult<(String, String)> {
    let abs = inside_repo(repo_root, path)?;
    let bytes = std::fs::read(&abs)
        .map_err(|_| "Le fichier n’existe plus dans l’arbre de travail : garde une des deux versions.".to_string())?;
    if bytes.len() > 200_000 {
        return Err("Fichier trop volumineux pour une résolution par l’IA".into());
    }
    if bytes.contains(&0) {
        return Err("Fichier binaire : garde une des deux versions.".into());
    }
    let marked = String::from_utf8_lossy(&bytes).into_owned();
    if !has_marker(&marked, '<') {
        return Err("Aucun marqueur de conflit dans ce fichier : il est peut-être déjà résolu (indexe-le).".into());
    }
    let operation = operation_in_progress(repo_root).map(|(_, label)| label);
    let incoming = ["MERGE_HEAD", "REBASE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"]
        .into_iter()
        .find(|r| git(repo_root, &["rev-parse", "--verify", "--quiet", r]).is_some());
    let branch = git(repo_root, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default();
    let base = git(repo_root, &["show", &format!(":1:{path}")]);
    let sides = incoming
        .and_then(|rev| {
            git(repo_root, &["log", "--left-right", "-n", "12", "--format=%m %s", &format!("HEAD...{rev}"), "--", path])
        })
        .map(|out| {
            out.lines()
                .filter(|l| l.len() > 2)
                .map(|l| {
                    if l.starts_with('<') {
                        format!("current (HEAD): {}", &l[2..])
                    } else {
                        format!("incoming: {}", &l[2..])
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        });
    let mut prompt = format!("File: {path}\n");
    if let Some(op) = operation {
        prompt.push_str(&format!("Operation: {op}\n"));
    }
    prompt.push_str(&format!("HEAD (the \"current\" side, between <<<<<<< and =======): {}\nThe \"incoming\" side is between ======= and >>>>>>>.\n", branch.trim()));
    if let Some(sides) = sides.filter(|s| !s.is_empty()) {
        prompt.push_str(&format!("\nCommits touching this file on each side:\n{sides}\n"));
    }
    if let Some(base) = base.filter(|_| marked.len() < 80_000) {
        prompt.push_str(&format!("\nCommon ancestor version of the file:\n<base>\n{base}\n</base>\n"));
    }
    prompt.push_str(&format!("\nFile with conflict markers:\n<conflicted>\n{marked}\n</conflicted>"));
    let answer = ask_claude(&prompt, RESOLVE_SYSTEM, repo_root, Duration::from_secs(300))?;
    let (Some(start), Some(end)) = (answer.find("<resolved>"), answer.rfind("</resolved>")) else {
        return Err("Réponse de Claude illisible : réessaie.".into());
    };
    if end <= start {
        return Err("Réponse de Claude illisible : réessaie.".into());
    }
    let mut content = answer[start + "<resolved>".len()..end].to_string();
    content = content.strip_prefix("\r\n").or_else(|| content.strip_prefix('\n')).unwrap_or(&content).to_string();
    content = content.strip_suffix("\r\n").or_else(|| content.strip_suffix('\n')).unwrap_or(&content).to_string();
    if marked.ends_with('\n') {
        content.push_str(if marked.contains("\r\n") { "\r\n" } else { "\n" });
    }
    if has_marker(&content, '<') || has_marker(&content, '>') {
        return Err("Claude a laissé des marqueurs de conflit : réessaie ou résous à la main.".into());
    }
    let explanation = answer
        .find("<explanation>")
        .and_then(|s| answer[s..].find("</explanation>").map(|e| answer[s + 13..s + e].trim().to_string()))
        .unwrap_or_default();
    Ok((content, explanation))
}

const PR_SYSTEM: &str = "You write GitHub pull request descriptions. Output ONLY the title on the first line, then a blank line, then the description in GitHub Markdown. No code fences around the whole answer, no preamble, no explanation of your choices.";

/// A title and a description for a pull request of the current branch into `base`, from its
/// commits and its diff: (title, body).
pub fn pull_request_description(repo_root: &str, base: &str) -> GitResult<(String, String)> {
    // The base as the remote has it when known: the local one may be behind.
    let remote_base = format!("origin/{base}");
    let base_ref = if git(repo_root, &["rev-parse", "--verify", "--quiet", &remote_base]).is_some() {
        remote_base
    } else {
        base.to_string()
    };
    let range = format!("{base_ref}...HEAD");
    let commits = git(repo_root, &["log", "--format=- %s%n%b", &format!("{base_ref}..HEAD")]).unwrap_or_default();
    if commits.trim().is_empty() {
        return Err(format!("Aucun commit à proposer : la branche n’a rien de plus que {base}"));
    }
    let diff_stat = git(repo_root, &["diff", "--no-color", "--stat=120", &range]).unwrap_or_default();
    let diff = git(repo_root, &["diff", "--no-color", "--no-ext-diff", "--find-renames", &range]).unwrap_or_default();
    let branch = git(repo_root, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default();
    let prompt = format!(
        "Write the pull request for the branch below, to be merged into `{base}`.\n\nRules:\n- Title: at most 72 characters, says what the change does for the project; follow the commits' conventions (format, language).\n- Description: in the language of the commits. A short summary of what changes and why, then a bulleted list of the notable changes. Add a \"How to test\" section only when the diff makes it obvious.\n- Never invent facts that the commits and the diff do not show.\n\nBranch: {}\n\nCommits:\n{}\n\nFiles changed:\n{}\n\nDiff:\n{}",
        branch.trim(),
        commits.trim(),
        diff_stat.trim(),
        bound_diff(&diff)
    );
    let answer = ask_claude(&prompt, PR_SYSTEM, repo_root, Duration::from_secs(180))?;
    let answer = clean_commit_message(&answer);
    let (title, body) = answer.split_once('\n').unwrap_or((answer.as_str(), ""));
    let title = title.trim().trim_start_matches('#').trim().to_string();
    Ok((title, body.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_answers_and_bounds_diffs() {
        assert_eq!(clean_commit_message("```\nfeat: add x\n```"), "feat: add x");
        assert_eq!(clean_commit_message("\"fix: y\""), "fix: y");
        let diff = "diff --git a/Cargo.lock b/Cargo.lock\n+lots\ndiff --git a/src/a.rs b/src/a.rs\n+x\n";
        let bounded = bound_diff(diff);
        assert!(bounded.contains("lockfile mis à jour"));
        assert!(bounded.contains("src/a.rs"));
        assert!(has_marker("a\n<<<<<<< HEAD\nb\n", '<'));
        assert!(!has_marker("a <<<<<<< b\n", '<'));
    }
}
