//! The language servers Capitaine installs itself when the machine has none, as Zed does: in its
//! data folder (`<data>/lsp/<server>`), from a GitHub release, with npm (the machine's Node, or one
//! downloaded beside them), or with `go install` / `dotnet tool install` for the languages whose
//! toolchain is there anyway. Nothing outside that folder is touched.
//!
//! An installation goes into a temporary folder renamed once complete: a half-done one never
//! looks installed. One that failed isn't tried again until Capitaine restarts.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::servers::{Asset, Managed, Method, ServerSpec, executable_names};

/// An npm or go install that runs longer than this is given up.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(600);

/// A server ready to start.
pub(crate) struct Program {
    pub path: PathBuf,
    pub args: &'static [&'static str],
    /// Folders its own commands need on the PATH (`node` for an npm server).
    pub path_dirs: Vec<PathBuf>,
}

/// The servers being installed, by name, for the header.
static INSTALLING: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);
/// One installation at a time per folder (the CSS, HTML and JSON servers share theirs).
type FolderLock = Arc<Mutex<()>>;
static LOCKS: LazyLock<Mutex<HashMap<&'static str, FolderLock>>> = LazyLock::new(Default::default);
/// Why an installation failed, by folder: not tried again before a restart.
static FAILED: LazyLock<Mutex<HashMap<&'static str, String>>> = LazyLock::new(Default::default);
/// Node's own download, shared by every npm server.
static NODE_LOCK: Mutex<()> = Mutex::new(());

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// True while Capitaine installs this server.
pub fn installing(server: &str) -> bool {
    lock(&INSTALLING).contains(server)
}

/// Where the installed servers live.
pub fn root() -> PathBuf {
    store::paths::data_dir().join("lsp")
}

fn args_of(spec: &ServerSpec, command: &str) -> &'static [&'static str] {
    spec.commands.iter().find(|(c, _)| *c == command).map(|(_, a)| *a).unwrap_or(&[])
}

/// The server as Capitaine installed it, if it did.
pub(crate) fn installed(spec: &ServerSpec) -> Option<Program> {
    let managed = spec.managed.as_ref()?;
    let dir = root().join(managed.dir);
    if !dir.is_dir() {
        return None;
    }
    let names = executable_names(managed.command);
    let (path, path_dirs) = match &managed.method {
        Method::Npm(_) => {
            let bin = dir.join("node_modules").join(".bin");
            let path = names.iter().map(|n| bin.join(n)).find(|p| p.is_file())?;
            (path, node_dir().into_iter().collect())
        }
        Method::GitHub { .. } => (find_file(&dir, &names, 5)?, Vec::new()),
        Method::Go(_) | Method::Dotnet(_) => (names.iter().map(|n| dir.join(n)).find(|p| p.is_file())?, Vec::new()),
    };
    Some(Program { path, args: args_of(spec, managed.command), path_dirs })
}

/// Installs the server, unless another editor just did, and says where it is.
pub(crate) fn install(spec: &'static ServerSpec) -> Result<Program, String> {
    let managed = spec.managed.as_ref().ok_or_else(|| format!("Capitaine ne sait pas installer {}", spec.name))?;
    let folder = lock(&LOCKS).entry(managed.dir).or_default().clone();
    let _one_at_a_time = lock(&folder);
    if let Some(program) = installed(spec) {
        return Ok(program);
    }
    if let Some(error) = lock(&FAILED).get(managed.dir) {
        return Err(error.clone());
    }
    lock(&INSTALLING).insert(spec.name);
    let result = install_into(managed);
    lock(&INSTALLING).remove(spec.name);
    if let Err(error) = &result {
        log::warn!("lsp: installing {} failed: {error}", spec.name);
        lock(&FAILED).insert(managed.dir, error.clone());
    }
    result?;
    installed(spec).ok_or_else(|| format!("{} introuvable après son installation", managed.command))
}

fn install_into(managed: &Managed) -> Result<(), String> {
    let root = root();
    let target = root.join(managed.dir);
    let partial = root.join(format!(".{}.partial", managed.dir));
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial).map_err(|e| e.to_string())?;
    let result = match &managed.method {
        Method::Npm(packages) => npm_install(&partial, packages),
        Method::GitHub { repo, assets } => github_install(&partial, repo, assets, managed.command),
        Method::Go(package) => go_install(&partial, package),
        Method::Dotnet(tool) => dotnet_install(&partial, tool),
    };
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(&partial);
        return Err(error);
    }
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(&partial, &target).map_err(|e| e.to_string())
}

/// This system, as release assets name it.
fn platform() -> (&'static str, &'static str) {
    let os = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    };
    (os, std::env::consts::ARCH)
}

fn matches(asset: &Asset, os: &str, arch: &str) -> bool {
    (asset.os == "*" || asset.os == os) && (asset.arch == "*" || asset.arch == arch)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(60)).build()
}

fn get_json(url: &str) -> Result<Value, String> {
    agent()
        .get(url)
        .set("User-Agent", "Capitaine")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("{url} : {e}"))?
        .into_json()
        .map_err(|e| e.to_string())
}

fn download(url: &str, to: &Path) -> Result<(), String> {
    let response = agent().get(url).set("User-Agent", "Capitaine").call().map_err(|e| format!("{url} : {e}"))?;
    let mut file = File::create(to).map_err(|e| e.to_string())?;
    std::io::copy(&mut response.into_reader(), &mut file).map_err(|e| format!("téléchargement interrompu : {e}"))?;
    Ok(())
}

/// The newest release's asset for this system, from the repository's last few releases (some
/// repositories publish other things between two releases of the server).
fn github_install(dir: &Path, repo: &str, assets: &[Asset], command: &str) -> Result<(), String> {
    let (os, arch) = platform();
    let wanted: Vec<&Asset> = assets.iter().filter(|a| matches(a, os, arch)).collect();
    if wanted.is_empty() {
        return Err(format!("{repo} ne publie rien pour {os} {arch}"));
    }
    let releases = get_json(&format!("https://api.github.com/repos/{repo}/releases?per_page=10"))?;
    let (name, url) = releases
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .find_map(|release| {
            release["assets"].as_array()?.iter().find_map(|asset| {
                let name = asset["name"].as_str()?;
                wanted
                    .iter()
                    .any(|w| name.starts_with(w.prefix) && name.ends_with(w.suffix))
                    .then(|| (name.to_string(), asset["browser_download_url"].as_str().unwrap_or_default().to_string()))
            })
        })
        .ok_or_else(|| format!("aucune version de {repo} pour {os} {arch}"))?;
    let archive = dir.join(&name);
    download(&url, &archive)?;
    unpack(&archive, dir, command)?;
    let _ = std::fs::remove_file(&archive);
    let program = find_file(dir, &executable_names(command), 5).ok_or_else(|| format!("{command} absent de {name}"))?;
    make_executable(&program)
}

/// Unpacks an archive (or a lone compressed program, named after `command`) into `dir`.
fn unpack(archive: &Path, dir: &Path, command: &str) -> Result<(), String> {
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let open = || File::open(archive).map_err(|e| e.to_string());
    let exe = if cfg!(windows) { format!("{command}.exe") } else { command.to_string() };
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        tar::Archive::new(flate2::read::GzDecoder::new(open()?)).unpack(dir).map_err(|e| format!("{name} : {e}"))
    } else if name.ends_with(".tar.xz") {
        let mut tar = Command::new("tar");
        tar.arg("-xJf").arg(archive).arg("-C").arg(dir);
        run(tar, "tar")
    } else if name.ends_with(".zip") {
        zip::ZipArchive::new(open()?).and_then(|mut z| z.extract(dir)).map_err(|e| format!("{name} : {e}"))
    } else if name.ends_with(".gz") {
        let mut out = File::create(dir.join(exe)).map_err(|e| e.to_string())?;
        std::io::copy(&mut flate2::read::GzDecoder::new(open()?), &mut out).map_err(|e| format!("{name} : {e}"))?;
        Ok(())
    } else {
        std::fs::rename(archive, dir.join(exe)).map_err(|e| e.to_string())
    }
}

/// The first file called one of `names`, at most `depth` folders down.
fn find_file(dir: &Path, names: &[String], depth: usize) -> Option<PathBuf> {
    let entries: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect();
    if let Some(found) = entries
        .iter()
        .map(|e| e.path())
        .find(|p| p.is_file() && p.file_name().is_some_and(|n| names.iter().any(|name| n == name.as_str())))
    {
        return Some(found);
    }
    if depth == 0 {
        return None;
    }
    entries.iter().map(|e| e.path()).filter(|p| p.is_dir()).find_map(|p| find_file(&p, names, depth - 1))
}

fn make_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    let _ = path;
    Ok(())
}

/// Runs a command to its end (at most [`COMMAND_TIMEOUT`]); its error output says why it failed.
fn run(mut command: Command, what: &str) -> Result<(), String> {
    let log = std::env::temp_dir().join(format!("capitaine-lsp-{}-{what}.log", std::process::id()));
    let stderr = File::create(&log).map_err(|e| e.to_string())?;
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(stderr);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().map_err(|e| format!("{what} ne démarre pas : {e}"))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < COMMAND_TIMEOUT => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&log);
                return Err(format!("{what} n’a pas fini à temps"));
            }
        }
    };
    let output = std::fs::read_to_string(&log).unwrap_or_default();
    let _ = std::fs::remove_file(&log);
    if status.success() {
        return Ok(());
    }
    let tail: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).rev().take(3).collect();
    let tail: Vec<&str> = tail.into_iter().rev().collect();
    Err(if tail.is_empty() { format!("{what} a échoué ({status})") } else { format!("{what} : {}", tail.join(" ")) })
}

/// The PATH for an installer: `extra` first, then the user's.
fn path_with(extra: &[&Path]) -> String {
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut parts: Vec<String> = extra.iter().map(|d| d.to_string_lossy().into_owned()).collect();
    parts.push(agents::cli::user_path().to_string());
    parts.join(sep)
}

fn system_program(command: &str) -> Option<PathBuf> {
    let names = executable_names(command);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    agents::cli::find_program(&names, agents::cli::user_path())
}

/// The folder of the `node` the npm servers run with: the machine's, or the one Capitaine
/// downloaded. None when there's neither yet.
fn node_dir() -> Option<PathBuf> {
    if let Some(node) = system_program("node") {
        return node.parent().map(Path::to_path_buf);
    }
    let names = executable_names("node");
    find_file(&root().join("node"), &names, 3).and_then(|p| p.parent().map(Path::to_path_buf))
}

/// `npm` and the folder of its `node`, downloading Node (the current LTS) when the machine has
/// none.
fn npm() -> Result<(PathBuf, PathBuf), String> {
    if let (Some(npm), Some(node)) = (system_program("npm"), system_program("node")) {
        return Ok((npm, node.parent().map(Path::to_path_buf).unwrap_or_default()));
    }
    let _one_at_a_time = lock(&NODE_LOCK);
    let target = root().join("node");
    if !target.is_dir() {
        download_node(&target)?;
    }
    let node = find_file(&target, &executable_names("node"), 3).ok_or("node absent de son installation")?;
    let dir = node.parent().map(Path::to_path_buf).unwrap_or_default();
    let npm = executable_names("npm")
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
        .ok_or("npm absent de l’installation de Node")?;
    Ok((npm, dir))
}

fn download_node(target: &Path) -> Result<(), String> {
    let index = get_json("https://nodejs.org/dist/index.json")?;
    let version = index
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["lts"].is_string())
        .and_then(|r| r["version"].as_str())
        .ok_or("aucune version LTS de Node")?
        .to_string();
    let os = match platform().0 {
        "macos" => "darwin",
        "windows" => "win",
        _ => "linux",
    };
    let arch = if std::env::consts::ARCH == "aarch64" { "arm64" } else { "x64" };
    let extension = if cfg!(windows) { "zip" } else { "tar.gz" };
    let name = format!("node-{version}-{os}-{arch}.{extension}");
    let partial = target.with_file_name(".node.partial");
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial).map_err(|e| e.to_string())?;
    let archive = partial.join(&name);
    let result = download(&format!("https://nodejs.org/dist/{version}/{name}"), &archive)
        .and_then(|()| unpack(&archive, &partial, "node"));
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(&partial);
        return Err(format!("Node : {error}"));
    }
    let _ = std::fs::remove_file(&archive);
    std::fs::rename(&partial, target).map_err(|e| e.to_string())
}

fn npm_install(dir: &Path, packages: &[&str]) -> Result<(), String> {
    let (npm, node_dir) = npm()?;
    let mut command = Command::new(npm);
    command
        .args(["install", "--no-fund", "--no-audit", "--no-update-notifier", "--prefix"])
        .arg(dir)
        .args(packages)
        .current_dir(dir)
        .env("PATH", path_with(&[&node_dir]));
    run(command, "npm install")
}

fn go_install(dir: &Path, package: &str) -> Result<(), String> {
    let go = system_program("go").ok_or("Go n’est pas installé")?;
    let mut command = Command::new(go);
    command.args(["install", package]).env("GOBIN", dir).env("PATH", path_with(&[]));
    run(command, "go install")
}

fn dotnet_install(dir: &Path, tool: &str) -> Result<(), String> {
    let dotnet = system_program("dotnet").ok_or(".NET n’est pas installé")?;
    let mut command = Command::new(dotnet);
    command.args(["tool", "install", tool, "--tool-path"]).arg(dir).env("PATH", path_with(&[]));
    run(command, "dotnet tool install")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("capitaine-lsp-install-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn picks_the_asset_for_this_system() {
        let any = Asset { os: "*", arch: "*", prefix: "server.zip", suffix: "" };
        let mac = Asset { os: "macos", arch: "*", prefix: "clangd-mac-", suffix: ".zip" };
        let linux_arm = Asset { os: "linux", arch: "aarch64", prefix: "", suffix: "" };
        assert!(matches(&any, "linux", "x86_64"));
        assert!(matches(&mac, "macos", "aarch64"));
        assert!(!matches(&mac, "linux", "x86_64"));
        assert!(!matches(&linux_arm, "linux", "x86_64"));
    }

    #[test]
    fn unpacks_a_lone_program_and_archives() {
        // A gzipped program, as rust-analyzer and taplo publish them.
        let dir = scratch("gz");
        let archive = dir.join("tool-x86_64.gz");
        let mut gz = flate2::write::GzEncoder::new(File::create(&archive).unwrap(), flate2::Compression::fast());
        gz.write_all(b"#!/bin/sh\necho hi\n").unwrap();
        gz.finish().unwrap();
        unpack(&archive, &dir, "tool").unwrap();
        let program = find_file(&dir, &executable_names("tool"), 2).unwrap();
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "#!/bin/sh\necho hi\n");

        // A zip with the program in a folder, as clangd publishes it.
        let dir = scratch("zip");
        let archive = dir.join("clangd-linux-1.zip");
        let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
        zip.start_file("clangd_1/bin/clangd", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"binary").unwrap();
        zip.finish().unwrap();
        unpack(&archive, &dir, "clangd").unwrap();
        let program = find_file(&dir, &["clangd".to_string()], 5).unwrap();
        assert!(program.ends_with("clangd_1/bin/clangd"));

        // A tar.gz, as lua-language-server publishes it.
        let dir = scratch("tgz");
        let archive = dir.join("lua-language-server-3-linux-x64.tar.gz");
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            File::create(&archive).unwrap(),
            flate2::Compression::fast(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, "bin/lua-language-server", &b"lua"[..]).unwrap();
        tar.into_inner().unwrap().finish().unwrap();
        unpack(&archive, &dir, "lua-language-server").unwrap();
        assert!(dir.join("bin/lua-language-server").is_file());
    }

    /// Downloads Node as a machine without it would (network): `cargo test -p lsp -- --ignored`.
    #[test]
    #[ignore]
    fn downloads_node() {
        let target = scratch("node").join("node");
        download_node(&target).unwrap();
        let node = find_file(&target, &executable_names("node"), 3).unwrap();
        let version = Command::new(&node).arg("--version").output().unwrap();
        assert!(String::from_utf8_lossy(&version.stdout).starts_with('v'));
        let dir = node.parent().unwrap();
        assert!(executable_names("npm").iter().any(|n| dir.join(n).is_file()));
    }

    #[test]
    fn reports_why_a_command_failed() {
        if cfg!(windows) {
            return;
        }
        let mut command = Command::new("sh");
        command.args(["-c", "echo first >&2; echo 'npm error 404 not found' >&2; exit 1"]);
        let error = run(command, "npm install").unwrap_err();
        assert_eq!(error, "npm install : first npm error 404 not found");
    }
}
