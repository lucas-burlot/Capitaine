//! The local Docker engine through the `docker` CLI: it already knows the user's context (Docker
//! Desktop, Colima, rootless socket…), which talking to the socket would not.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    /// Published on the host (None: exposed inside the container only).
    pub host: Option<u16>,
    pub container: u16,
    pub protocol: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    /// `running`, `exited`, `paused`…
    pub state: String,
    /// `healthy`, `unhealthy`, `starting`.
    pub health: Option<String>,
    /// Docker's own wording, e.g. `Up 6 days (healthy)`.
    pub status: String,
    pub ports: Vec<Port>,
    pub compose_project: Option<String>,
    pub compose_service: Option<String>,
    /// Folder the compose project was started from: ties the container to a Capitaine project.
    pub compose_dir: Option<String>,
}

impl Container {
    pub fn belongs_to(&self, project_path: &str) -> bool {
        self.compose_dir
            .as_deref()
            .is_some_and(|d| Path::new(d).starts_with(project_path) || Path::new(project_path).starts_with(d))
    }
}

pub enum ListResult {
    Ok(Vec<Container>),
    /// No docker CLI found.
    Missing,
    /// The CLI is there but the engine didn't answer.
    Daemon(String),
}

fn docker() -> Option<&'static PathBuf> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let name = if cfg!(windows) { "docker.exe" } else { "docker" };
            let path = std::env::var_os("PATH").unwrap_or_default();
            let fallback: Vec<PathBuf> = if cfg!(windows) {
                vec![PathBuf::from(r"C:\Program Files\Docker\Docker\resources\bin")]
            } else {
                ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin", "/Applications/Docker.app/Contents/Resources/bin"]
                    .iter()
                    .map(PathBuf::from)
                    .collect()
            };
            std::env::split_paths(&path).chain(fallback).map(|d| d.join(name)).find(|p| p.is_file())
        })
        .as_ref()
}

fn run(args: &[&str]) -> Result<String, String> {
    let cli = docker().ok_or("La commande docker est introuvable.")?;
    let out = Command::new(cli).args(args).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let text = String::from_utf8_lossy(&out.stderr).trim().lines().take(4).collect::<Vec<_>>().join("\n");
        Err(if text.is_empty() { format!("docker {} a échoué", args.first().unwrap_or(&"")) } else { text })
    }
}

// One JSON object per container. Labels are read one by one: the `.Labels` string can't be split
// reliably (values contain commas).
const PS_FORMAT: &str = r#"{"id":{{json .ID}},"name":{{json .Names}},"image":{{json .Image}},"state":{{json .State}},"status":{{json .Status}},"ports":{{json .Ports}},"composeProject":{{json (.Label "com.docker.compose.project")}},"composeService":{{json (.Label "com.docker.compose.service")}},"composeDir":{{json (.Label "com.docker.compose.project.working_dir")}}}"#;

/// `0.0.0.0:3003->3000/tcp, [::]:3003->3000/tcp, 9000/tcp` → one entry per distinct mapping.
pub fn parse_ports(text: &str) -> Vec<Port> {
    let mut ports: Vec<Port> = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (mapping, protocol) = match part.rsplit_once('/') {
            Some((m, p)) => (m, p.to_string()),
            None => continue,
        };
        let first = |range: &str| range.split('-').next().and_then(|n| n.parse::<u16>().ok());
        let port = match mapping.split_once("->") {
            Some((host, container)) => {
                let host_port = host.rsplit(':').next().and_then(first);
                let Some(container) = first(container) else { continue };
                Port { host: host_port, container, protocol }
            }
            None => {
                let Some(container) = first(mapping) else { continue };
                Port { host: None, container, protocol }
            }
        };
        if !ports.contains(&port) {
            ports.push(port);
        }
    }
    ports
}

fn health_of(status: &str) -> Option<String> {
    if status.contains("(healthy)") {
        Some("healthy".into())
    } else if status.contains("(unhealthy)") {
        Some("unhealthy".into())
    } else if status.contains("(health: starting)") {
        Some("starting".into())
    } else {
        None
    }
}

pub fn list() -> ListResult {
    if docker().is_none() {
        return ListResult::Missing;
    }
    match run(&["ps", "--all", "--no-trunc", "--format", PS_FORMAT]) {
        Ok(out) => ListResult::Ok(
            out.lines()
                .filter_map(|line| {
                    let raw: Value = serde_json::from_str(line).ok()?;
                    let text = |k: &str| raw[k].as_str().unwrap_or_default().to_string();
                    let optional = |k: &str| raw[k].as_str().filter(|s| !s.is_empty()).map(String::from);
                    let status = text("status");
                    let id = text("id");
                    if id.is_empty() {
                        return None;
                    }
                    let state = optional("state")
                        .unwrap_or_else(|| if status.starts_with("Up") { "running".into() } else { "exited".into() });
                    Some(Container {
                        id,
                        name: text("name").split(',').next().unwrap_or_default().to_string(),
                        image: text("image"),
                        state,
                        health: health_of(&status),
                        ports: parse_ports(&text("ports")),
                        status,
                        compose_project: optional("composeProject"),
                        compose_service: optional("composeService"),
                        compose_dir: optional("composeDir"),
                    })
                })
                .collect(),
        ),
        Err(e) => ListResult::Daemon(e),
    }
}

fn valid_id(id: &str) -> bool {
    (12..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `start`, `stop` or `restart`.
pub fn action(id: &str, action: &str) -> Result<(), String> {
    if !valid_id(id) || !["start", "stop", "restart"].contains(&action) {
        return Err("Action invalide".into());
    }
    run(&[action, id]).map(|_| ())
}

/// stdout and stderr merged, colour codes stripped.
pub fn logs(id: &str, tail: usize) -> Result<String, String> {
    if !valid_id(id) {
        return Err("Identifiant de conteneur invalide".into());
    }
    let cli = docker().ok_or("La commande docker est introuvable.")?;
    let out = Command::new(cli)
        .args(["logs", "--tail", &tail.clamp(1, 2000).to_string(), id])
        .output()
        .map_err(|e| e.to_string())?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(ui::text::strip_ansi(&text))
}

/// What to type in a terminal to get a shell inside a running container: bash when the image has
/// it, sh otherwise.
pub fn shell_command(name: &str) -> Option<String> {
    let valid = !name.is_empty()
        && name.chars().next()?.is_ascii_alphanumeric()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    if !valid {
        return None;
    }
    let cli = docker()?.to_string_lossy().into_owned();
    let cli = if cli.chars().all(|c| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c)) {
        cli
    } else {
        format!("'{}'", cli.replace('\'', r"'\''"))
    };
    Some(format!("{cli} exec -it {name} sh -c 'command -v bash >/dev/null 2>&1 && exec bash || exec sh'"))
}

/// A container's state, in words: `running` → `En marche`.
pub fn state_label(state: &str) -> &'static str {
    match state {
        "running" => "En marche",
        "exited" => "Arrêté",
        "paused" => "En pause",
        "restarting" => "Redémarre",
        "created" => "Créé",
        "removing" => "Suppression",
        "dead" => "Hors service",
        _ => "Inconnu",
    }
}

/// Docker's English duration (`3 days`, `About an hour`) in French.
fn duration_fr(text: &str) -> String {
    match text.trim() {
        "Less than a second" => return "moins d'une seconde".into(),
        "About a minute" => return "environ une minute".into(),
        "About an hour" => return "environ une heure".into(),
        _ => {}
    }
    let Some((count, unit)) = text.trim().split_once(' ') else { return text.to_string() };
    let unit = match unit.trim_end_matches('s') {
        "second" => "seconde",
        "minute" => "minute",
        "hour" => "heure",
        "day" => "jour",
        "week" => "semaine",
        "month" => return format!("{count} mois"),
        "year" => "an",
        _ => return text.to_string(),
    };
    let plural = if count == "1" { "" } else { "s" };
    format!("{count} {unit}{plural}")
}

/// Since when the container is in its state, from Docker's status: `Up 3 days (healthy)` → `depuis
/// 3 jours`, `Exited (0) 2 hours ago` → `il y a 2 heures`. Docker's own words otherwise.
pub fn since(status: &str) -> String {
    if let Some(rest) = status.strip_prefix("Up ") {
        // The health, `(healthy)`, is shown on its own.
        return format!("depuis {}", duration_fr(rest.split(" (").next().unwrap_or(rest)));
    }
    // `Exited (0) 2 hours ago`, `Restarting (1) 5 seconds ago`: the code is shown on its own.
    if let Some((_, rest)) = status.split_once(") ")
        && let Some(ago) = rest.strip_suffix(" ago")
    {
        return format!("il y a {}", duration_fr(ago));
    }
    status.to_string()
}

/// The exit code in `Exited (137) 2 hours ago`.
pub fn exit_code(status: &str) -> Option<i32> {
    let rest = status.strip_prefix("Exited (")?;
    rest.split(')').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ports() {
        let ports = parse_ports("0.0.0.0:3003->3000/tcp, [::]:3003->3000/tcp, 9000/tcp");
        assert_eq!(
            ports,
            vec![
                Port { host: Some(3003), container: 3000, protocol: "tcp".into() },
                Port { host: None, container: 9000, protocol: "tcp".into() }
            ]
        );
        assert!(shell_command("bad name").is_none());
    }

    #[test]
    fn statuses_in_french() {
        assert_eq!(since("Up 3 days (healthy)"), "depuis 3 jours");
        assert_eq!(since("Up 1 hour"), "depuis 1 heure");
        assert_eq!(since("Up About an hour"), "depuis environ une heure");
        assert_eq!(since("Up 5 seconds (health: starting)"), "depuis 5 secondes");
        assert_eq!(since("Exited (137) 2 months ago"), "il y a 2 mois");
        assert_eq!(exit_code("Exited (137) 2 months ago"), Some(137));
        assert_eq!(since("Created"), "Created");
        assert_eq!(state_label("running"), "En marche");
    }
}
