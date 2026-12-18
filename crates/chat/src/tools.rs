//! How tool calls read in the chat: an icon, what the tool does, what it acts on.

use serde_json::{Map, Value};

pub struct ToolDisplay {
    pub icon: &'static str,
    pub title: String,
    pub detail: String,
}

fn str_of<'a>(input: &'a Map<String, Value>, key: &str) -> &'a str {
    input.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A path shown relative to the chat's folder when it's inside it.
pub fn short_path(path: &str, cwd: &str) -> String {
    let base = cwd.trim_end_matches(['/', '\\']);
    if !base.is_empty()
        && (path == base || path.starts_with(&format!("{base}/")) || path.starts_with(&format!("{base}\\")))
    {
        let rest = &path[base.len()..];
        let rest = rest.trim_start_matches(['/', '\\']);
        return if rest.is_empty() { ".".into() } else { rest.into() };
    }
    path.into()
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    if text.contains('\n') { format!("{line} …") } else { line.into() }
}

fn summarize(input: &Map<String, Value>) -> String {
    input
        .values()
        .filter_map(Value::as_str)
        .find(|v| !v.trim().is_empty())
        .map(|v| first_line(v).chars().take(160).collect())
        .unwrap_or_default()
}

pub fn display(name: &str, input: &Map<String, Value>, cwd: &str) -> ToolDisplay {
    let raw_path = [str_of(input, "file_path"), str_of(input, "notebook_path"), str_of(input, "path")]
        .into_iter()
        .find(|p| !p.is_empty())
        .unwrap_or_default();
    let path = short_path(raw_path, cwd);
    let within = |pattern: &str| if path.is_empty() { pattern.to_string() } else { format!("{pattern}  dans {path}") };
    let d = |icon, title: &str, detail: String| ToolDisplay { icon, title: title.into(), detail };
    match name {
        "Bash" => {
            let title = Some(str_of(input, "description")).filter(|t| !t.is_empty()).unwrap_or("Commande");
            d("square-terminal", title, first_line(str_of(input, "command")))
        }
        "BashOutput" | "Monitor" => d("square-terminal", "Sortie de commande", str_of(input, "bash_id").to_string()),
        "Read" => {
            let range = match (input.get("offset").and_then(Value::as_u64), input.get("limit").and_then(Value::as_u64))
            {
                (Some(o), Some(l)) => format!(" · lignes {o}–{}", o + l),
                (Some(o), None) => format!(" · lignes {o}–…"),
                _ => String::new(),
            };
            d("file-text", "Lecture", format!("{path}{range}"))
        }
        "Write" => d("file-plus", "Écriture", path),
        "Edit" | "MultiEdit" | "NotebookEdit" => d("file-pen", "Modification", path),
        "Grep" => d("search", "Recherche", within(str_of(input, "pattern"))),
        "Glob" => d("folder-search", "Fichiers", within(str_of(input, "pattern"))),
        "WebFetch" => d("globe", "Page web", str_of(input, "url").into()),
        "WebSearch" => d("globe", "Recherche web", str_of(input, "query").into()),
        "Task" | "Agent" => {
            let title = Some(str_of(input, "subagent_type")).filter(|t| !t.is_empty()).unwrap_or("Sous-agent");
            d("bot", title, str_of(input, "description").into())
        }
        "TodoWrite" => d("list-checks", "Tâches", String::new()),
        "AskUserQuestion" => d("circle-question-mark", "Question", String::new()),
        "ExitPlanMode" => d("clipboard-list", "Plan", String::new()),
        "Skill" => d(
            "sparkles",
            "Skill",
            [str_of(input, "skill"), str_of(input, "command")]
                .into_iter()
                .find(|s| !s.is_empty())
                .unwrap_or_default()
                .into(),
        ),
        _ if name.starts_with("mcp__") => {
            let parts: Vec<&str> = name.split("__").collect();
            let title = format!(
                "{} · {}",
                parts.get(1).unwrap_or(&""),
                parts.get(2..).map(|p| p.join("__")).unwrap_or_default()
            );
            ToolDisplay { icon: "plug", title, detail: summarize(input) }
        }
        _ => ToolDisplay { icon: "wrench", title: name.into(), detail: summarize(input) },
    }
}

/// Permission prompt wording: "Claude veut …", with the agent's name.
pub fn permission_title(name: &str, agent: &str) -> String {
    match name {
        "Bash" => format!("{agent} veut lancer une commande"),
        "Write" => format!("{agent} veut créer un fichier"),
        "Edit" | "MultiEdit" | "NotebookEdit" => format!("{agent} veut modifier un fichier"),
        "WebFetch" => format!("{agent} veut ouvrir une page web"),
        "WebSearch" => format!("{agent} veut faire une recherche web"),
        "Read" => format!("{agent} veut lire un fichier"),
        _ if name.starts_with("mcp__") => {
            format!("{agent} veut utiliser {}", name.split("__").skip(1).collect::<Vec<_>>().join(" · "))
        }
        _ => format!("{agent} veut utiliser {name}"),
    }
}

/// Tool calls that stay on their own row instead of folding into a group: they're moments, not steps.
pub fn is_standalone(name: &str) -> bool {
    matches!(name, "TodoWrite" | "AskUserQuestion" | "ExitPlanMode")
}

/// "3 fichiers lus, 2 commandes, 1 modification": what a run of tool calls did, in order of first use.
pub fn summarize_tools<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let kind = |n: &str| -> (&'static str, &'static str) {
        match n {
            "Read" => ("fichier lu", "fichiers lus"),
            "Edit" | "MultiEdit" | "NotebookEdit" | "Write" => ("modification", "modifications"),
            "Bash" | "BashOutput" | "Monitor" | "KillShell" => ("commande", "commandes"),
            "Grep" | "Glob" => ("recherche", "recherches"),
            "WebSearch" => ("recherche web", "recherches web"),
            "WebFetch" => ("page web", "pages web"),
            "Task" | "Agent" => ("sous-agent", "sous-agents"),
            "Skill" => ("skill", "skills"),
            _ => ("autre outil", "autres outils"),
        }
    };
    let mut counts: Vec<((&str, &str), usize)> = Vec::new();
    for name in names {
        let k = kind(name);
        match counts.iter_mut().find(|(c, _)| c.0 == k.0) {
            Some((_, n)) => *n += 1,
            None => counts.push((k, 1)),
        }
    }
    counts
        .iter()
        .map(|((one, many), n)| format!("{n} {}", if *n > 1 { many } else { one }))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn format_duration(ms: u64) -> String {
    let seconds = (ms + 500) / 1000;
    if seconds < 60 { format!("{seconds} s") } else { format!("{} min {:02}", seconds / 60, seconds % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes() {
        assert_eq!(
            summarize_tools(["Read", "Bash", "Read", "Edit"].into_iter()),
            "2 fichiers lus, 1 commande, 1 modification"
        );
        assert_eq!(short_path("/a/b/c.rs", "/a/b"), "c.rs");
        assert_eq!(format_duration(61_000), "1 min 01");
    }
}
