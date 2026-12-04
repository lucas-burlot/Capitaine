//! Every Claude Code configuration file that applies to a project: the user's own (~/.claude), the
//! project's (.claude/ and CLAUDE.md), and those of the plugins installed for it.

use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Skill,
    Agent,
    Command,
    Rule,
    Memory,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Skill => "Skills",
            Kind::Agent => "Agents",
            Kind::Command => "Commands",
            Kind::Rule => "Rules",
            Kind::Memory => "CLAUDE.md",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    Project,
    User,
    Plugin,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::Project => "Projet",
            Scope::User => "Utilisateur",
            Scope::Plugin => "Plugin",
        }
    }
}

/// Front matter values: plain strings, or lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Meta {
    Text(String),
    List(Vec<String>),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub kind: Kind,
    pub scope: Scope,
    /// As Claude Code knows it (plugin items are namespaced `plugin:name`).
    pub name: String,
    pub description: Option<String>,
    pub path: PathBuf,
    pub plugin: Option<String>,
    /// The plugin is turned off in `enabledPlugins`.
    pub disabled: bool,
    /// Rules only: the globs it is limited to.
    pub paths: Option<Vec<String>>,
    pub meta: BTreeMap<String, Meta>,
}

#[derive(Clone)]
struct Source {
    scope: Scope,
    plugin: Option<String>,
    disabled: bool,
}

/// Folders nested deeper than this under agents/, commands/ or rules/ are not looked at.
const MAX_DEPTH: usize = 4;
/// Front matter and the first lines are all we need from a file.
const HEAD_BYTES: u64 = 16 * 1024;
const MAX_DESCRIPTION: usize = 2000;

pub fn list(project_root: Option<&str>) -> Vec<Item> {
    let user_dir = crate::sessions::config_dir();
    let user = Source { scope: Scope::User, plugin: None, disabled: false };
    let project = Source { scope: Scope::Project, plugin: None, disabled: false };
    let mut items = Vec::new();
    if let Some(root) = project_root {
        let root = Path::new(root);
        items.extend(scan_config_dir(&root.join(".claude"), &project, true));
        items.extend(memory_files(
            &[
                (root.join("CLAUDE.md"), "CLAUDE.md"),
                (root.join(".claude/CLAUDE.md"), ".claude/CLAUDE.md"),
                (root.join("CLAUDE.local.md"), "CLAUDE.local.md"),
            ],
            &project,
        ));
    }
    items.extend(scan_config_dir(&user_dir, &user, true));
    items.extend(memory_files(&[(user_dir.join("CLAUDE.md"), "CLAUDE.md")], &user));
    for plugin in installed_plugins(&user_dir, project_root) {
        items.extend(scan_plugin(&plugin));
    }
    // The same file can be reached twice (a symlink, an import listed as memory too).
    let mut seen = HashSet::new();
    items.retain(|i| seen.insert((i.kind, i.path.clone())));
    items
}

fn scan_config_dir(base: &Path, source: &Source, with_rules: bool) -> Vec<Item> {
    let mut items = skills_in(&base.join("skills"), source);
    items.extend(markdown_in(&base.join("agents"), Kind::Agent, source));
    items.extend(markdown_in(&base.join("commands"), Kind::Command, source));
    if with_rules {
        items.extend(markdown_in(&base.join("rules"), Kind::Rule, source));
    }
    items
}

/// `skills/<name>/SKILL.md`.
fn skills_in(dir: &Path, source: &Source) -> Vec<Item> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut items: Vec<Item> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path().join("SKILL.md");
            let text = read_head(&path)?;
            Some(describe(Kind::Skill, path, &e.file_name().to_string_lossy(), source, &text))
        })
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    items
}

/// Every `.md` below `dir`; a file in a subfolder is named `folder:file`.
fn markdown_in(dir: &Path, kind: Kind, source: &Source) -> Vec<Item> {
    let mut files = Vec::new();
    walk_markdown(dir, 0, &mut files);
    files.sort();
    files
        .into_iter()
        .filter_map(|path| {
            let rel = path.strip_prefix(dir).ok()?.with_extension("");
            let name =
                rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join(":");
            let text = read_head(&path).unwrap_or_default();
            // An agent is defined by its front matter; a README.md next to the agents is not one.
            if kind == Kind::Agent && parse_front_matter(&text).0.is_empty() {
                return None;
            }
            Some(describe(kind, path, &name, source, &text))
        })
        .collect()
}

fn walk_markdown(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            walk_markdown(&path, depth + 1, out);
        } else if name.to_lowercase().ends_with(".md") {
            out.push(path);
        }
    }
}

/// CLAUDE.md files that exist, plus the Markdown files they import (`@path`), one level deep.
fn memory_files(candidates: &[(PathBuf, &str)], source: &Source) -> Vec<Item> {
    let mut items = Vec::new();
    for (path, label) in candidates {
        let Some(text) = read_head(path) else { continue };
        items.push(describe(Kind::Memory, path.clone(), label, source, &text));
        let dir = path.parent().unwrap_or(Path::new("/"));
        for imported in imports_of(&text, dir) {
            let Some(imported_text) = read_head(&imported) else { continue };
            let name = imported
                .strip_prefix(dir)
                .ok()
                .filter(|r| !r.components().any(|c| c == Component::ParentDir))
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| imported.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            let mut item = describe(Kind::Memory, imported, &name, source, &imported_text);
            item.description = Some(match item.description {
                Some(d) => format!("Importé par {label} · {d}"),
                None => format!("Importé par {label}"),
            });
            items.push(item);
        }
    }
    items
}

/// `@file.md` references outside code spans and fences.
fn imports_of(text: &str, dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        // Drop inline code spans.
        let mut plain = String::new();
        let mut in_code = false;
        for c in line.chars() {
            if c == '`' {
                in_code = !in_code;
            } else if !in_code {
                plain.push(c);
            }
        }
        for word in plain.split_whitespace() {
            let Some(reference) = word.strip_prefix('@') else { continue };
            let reference = reference.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '/');
            if !reference.ends_with(".md") || !reference.chars().all(|c| c.is_alphanumeric() || "./_-~".contains(c)) {
                continue;
            }
            let path = if let Some(rest) = reference.strip_prefix("~/") {
                store::paths::home_dir().join(rest)
            } else if reference.starts_with('/') {
                PathBuf::from(reference)
            } else {
                dir.join(reference)
            };
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

struct Plugin {
    id: String,
    install_path: PathBuf,
    disabled: bool,
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Plugins installed for every project (`user` scope) or for this one, from Claude Code's registry.
fn installed_plugins(user_dir: &Path, project_root: Option<&str>) -> Vec<Plugin> {
    let Some(registry) = read_json(&user_dir.join("plugins/installed_plugins.json")) else { return Vec::new() };
    let Some(plugins) = registry["plugins"].as_object() else { return Vec::new() };
    // `enabledPlugins` of the user's then the project's settings (the later one wins).
    let mut enabled: BTreeMap<String, bool> = BTreeMap::new();
    let mut files = vec![user_dir.join("settings.json")];
    if let Some(root) = project_root {
        files.push(Path::new(root).join(".claude/settings.json"));
        files.push(Path::new(root).join(".claude/settings.local.json"));
    }
    for file in files {
        if let Some(map) = read_json(&file).and_then(|s| s["enabledPlugins"].as_object().cloned()) {
            for (id, value) in map {
                if let Some(b) = value.as_bool() {
                    enabled.insert(id, b);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (id, installs) in plugins {
        let Some(installs) = installs.as_array() else { continue };
        let install = installs
            .iter()
            .find(|i| i["scope"] != "user" && project_root.is_some() && i["projectPath"].as_str() == project_root)
            .or_else(|| installs.iter().find(|i| i["scope"] == "user"));
        let Some(path) = install.and_then(|i| i["installPath"].as_str()) else { continue };
        out.push(Plugin {
            id: id.clone(),
            install_path: PathBuf::from(path),
            disabled: enabled.get(id) == Some(&false),
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// The plugin's skills/, agents/ and commands/, plus any extra folders its manifest names.
fn scan_plugin(plugin: &Plugin) -> Vec<Item> {
    let manifest = read_json(&plugin.install_path.join(".claude-plugin/plugin.json")).unwrap_or(Value::Null);
    let name = manifest["name"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| plugin.id.split('@').next().unwrap_or_default().to_string());
    let source = Source { scope: Scope::Plugin, plugin: Some(plugin.id.clone()), disabled: plugin.disabled };
    let dirs = |key: &str| -> Vec<PathBuf> {
        let mut dirs = vec![plugin.install_path.join(key)];
        let extra: Vec<String> = match &manifest[key] {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
            _ => Vec::new(),
        };
        for p in extra {
            let dir = plugin.install_path.join(&p);
            // A manifest path must stay inside the plugin.
            if !Path::new(&p).components().any(|c| matches!(c, Component::ParentDir | Component::RootDir))
                && !dirs.contains(&dir)
            {
                dirs.push(dir);
            }
        }
        dirs
    };
    let mut items = Vec::new();
    for dir in dirs("skills") {
        items.extend(skills_in(&dir, &source));
    }
    for dir in dirs("agents") {
        items.extend(markdown_in(&dir, Kind::Agent, &source));
    }
    for dir in dirs("commands") {
        items.extend(markdown_in(&dir, Kind::Command, &source));
    }
    for item in &mut items {
        item.name = format!("{name}:{}", item.name);
    }
    items
}

fn describe(kind: Kind, path: PathBuf, fallback_name: &str, source: &Source, text: &str) -> Item {
    let (data, body) = parse_front_matter(text);
    let text_of = |key: &str| match data.get(key) {
        Some(Meta::Text(t)) if !t.is_empty() => Some(t.clone()),
        _ => None,
    };
    // Commands and rules are named after their file; skills and agents may rename themselves.
    let name = match kind {
        Kind::Skill | Kind::Agent => text_of("name").unwrap_or_else(|| fallback_name.to_string()),
        _ => fallback_name.to_string(),
    };
    let description = text_of("description").or_else(|| first_line(&body)).map(|d| clip(&d));
    let paths = if kind == Kind::Rule {
        match data.get("paths").or_else(|| data.get("globs")) {
            Some(Meta::List(l)) if !l.is_empty() => Some(l.clone()),
            Some(Meta::Text(t)) => {
                Some(t.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect::<Vec<_>>())
                    .filter(|l| !l.is_empty())
            }
            _ => None,
        }
    } else {
        None
    };
    let meta =
        data.into_iter().filter(|(k, _)| !["name", "description", "paths", "globs"].contains(&k.as_str())).collect();
    Item {
        kind,
        scope: source.scope,
        name,
        description,
        path,
        plugin: source.plugin.clone(),
        disabled: source.disabled,
        paths,
        meta,
    }
}

fn clip(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > MAX_DESCRIPTION {
        format!("{}…", flat.chars().take(MAX_DESCRIPTION - 1).collect::<String>())
    } else {
        flat
    }
}

/// First line of prose, as Claude Code does for a command without a description.
fn first_line(body: &str) -> Option<String> {
    body.lines()
        .map(|l| l.trim_start_matches('#').trim())
        .find(|l| !l.is_empty() && !l.starts_with("<!--") && !l.starts_with('@'))
        .map(String::from)
}

fn unquote(value: &str) -> String {
    let v = value.trim();
    if v.len() >= 2 && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\''))) {
        let inner = &v[1..v.len() - 1];
        return if v.starts_with('"') {
            inner.replace("\\\"", "\"").replace("\\n", "\n")
        } else {
            inner.replace("''", "'")
        };
    }
    v.to_string()
}

/// Just enough YAML for front matter: `key: value`, folded / literal blocks and lists.
pub fn parse_front_matter(text: &str) -> (BTreeMap<String, Meta>, String) {
    let text = text.trim_start_matches('\u{feff}');
    let mut data = BTreeMap::new();
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else {
        return (data, text.to_string());
    };
    let Some(end) = rest.find("\n---").filter(|e| {
        rest[e + 4..].starts_with('\n') || rest[e + 4..].starts_with("\r\n") || rest[e + 4..].trim().is_empty()
    }) else {
        return (data, text.to_string());
    };
    let header = &rest[..end];
    let body = rest[end + 4..].trim_start_matches(['\r', '\n']).to_string();
    let lines: Vec<&str> = header.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let Some((key, value)) = line.split_once(':') else { continue };
        let key = key.trim();
        if key.is_empty() || key.starts_with(' ') || !key.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
            continue;
        }
        let value = value.trim();
        let mut block = Vec::new();
        while i < lines.len()
            && (lines[i].starts_with(' ')
                || lines[i].starts_with('\t')
                || lines[i].trim_start().starts_with("- ")
                || lines[i].trim().is_empty())
        {
            block.push(lines[i]);
            i += 1;
        }
        let meta = if matches!(value, ">" | "|" | ">-" | "|-" | ">+" | "|+") {
            let joined: Vec<&str> = block.iter().map(|l| l.trim()).collect();
            Meta::Text(if value.starts_with('>') { joined.join(" ") } else { joined.join("\n") }.trim().to_string())
        } else if value.is_empty() && block.iter().any(|l| l.trim_start().starts_with("- ")) {
            Meta::List(block.iter().filter_map(|l| l.trim_start().strip_prefix("- ")).map(unquote).collect())
        } else if value.starts_with('[') && value.ends_with(']') {
            Meta::List(value[1..value.len() - 1].split(',').map(unquote).filter(|v| !v.is_empty()).collect())
        } else {
            let mut parts = vec![value.to_string()];
            parts.extend(block.iter().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()));
            Meta::Text(unquote(&parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")))
        };
        data.insert(key.to_string(), meta);
    }
    (data, body)
}

/// The start of a text file, or None when it doesn't exist.
fn read_head(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    file.take(HEAD_BYTES).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_front_matter() {
        let text = "---\nname: review\ndescription: >\n  Revue du code\n  en profondeur\ntools: [Read, Grep]\npaths:\n  - src/**\n  - \"*.rs\"\n---\n# Titre\n";
        let (data, body) = parse_front_matter(text);
        assert_eq!(data["name"], Meta::Text("review".into()));
        assert_eq!(data["description"], Meta::Text("Revue du code en profondeur".into()));
        assert_eq!(data["tools"], Meta::List(vec!["Read".into(), "Grep".into()]));
        assert_eq!(data["paths"], Meta::List(vec!["src/**".into(), "*.rs".into()]));
        assert_eq!(body, "# Titre\n");
        assert_eq!(first_line(&body).as_deref(), Some("Titre"));
    }

    #[test]
    fn finds_imports() {
        let found = imports_of("Voir @docs/rules.md et `@pas.md`\n```\n@non.md\n```\n", Path::new("/p"));
        assert_eq!(found, vec![PathBuf::from("/p/docs/rules.md")]);
    }
}
