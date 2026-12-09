//! Updates from this repository's GitHub releases (tagged `vX.Y.Z`): a card announces a new one with
//! its notes, and you choose when to install it. On macOS, with an AppImage and with the .deb the
//! new version replaces this one and Capitaine restarts; otherwise the downloaded installer opens.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::Value;

use ui::theme;

pub const RELEASES_PAGE: &str = "https://github.com/lucas-burlot/Capitaine/releases";
const RELEASES_API: &str = "https://api.github.com/repos/lucas-burlot/Capitaine/releases?per_page=30";
const TAG_PREFIX: &str = "v";
const FIRST_CHECK: Duration = Duration::from_secs(10);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: Vec<String>,
    pub url: String,
    /// The file for this platform and install kind.
    pub asset: Option<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
enum State {
    Idle,
    /// "Rechercher les mises à jour…": the answer is on its way.
    Checking,
    UpToDate,
    CheckFailed(String),
    Available(Release),
    Downloading(Release, u8),
    /// Ready to go in; the note says why the last try didn't (an install cancelled or refused).
    Ready(Release, Prepared, Option<String>),
    /// Linux: the package going in, behind the password dialog.
    Installing(Release),
    Failed(Release, String),
}

/// A downloaded update, and how it goes in.
#[derive(Clone, Debug, PartialEq)]
enum Prepared {
    /// An installer to open (deb, exe, or a disk image that couldn't be applied in place).
    Installer(PathBuf),
    /// The AppImage, already swapped in: restarting runs the new one.
    AppImage(PathBuf),
    /// Linux: the package to install as root; `exe` then starts the new version.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Deb { deb: PathBuf, exe: PathBuf },
    /// macOS: the new bundle, copied beside the running one; restarting swaps them.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Bundle { staged: PathBuf, bundle: PathBuf, dmg: PathBuf },
}

impl Prepared {
    fn restarts(&self) -> bool {
        !matches!(self, Prepared::Installer(_))
    }
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.trim_start_matches('v').split(['.', '-']).map(|p| p.parse::<u64>().ok());
    Some((parts.next()??, parts.next()??, parts.next().flatten().unwrap_or(0)))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse_version(candidate), parse_version(current)), (Some(a), Some(b)) if a > b)
}

/// How this copy was installed, which decides the file an update takes.
fn install_kind() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        return Some(".dmg");
    }
    if cfg!(windows) {
        return Some(".exe");
    }
    if std::env::var_os("APPIMAGE").is_some() {
        return Some(".AppImage");
    }
    let exe = std::env::current_exe().ok()?;
    exe.starts_with("/usr").then_some(".deb")
}

fn pick_asset(assets: &[Value]) -> Option<(String, String)> {
    let suffix = install_kind()?;
    let arch = std::env::consts::ARCH;
    let candidates: Vec<(String, String)> = assets
        .iter()
        .filter_map(|a| Some((a["name"].as_str()?.to_string(), a["browser_download_url"].as_str()?.to_string())))
        .filter(|(name, _)| name.ends_with(suffix))
        .collect();
    let matches_arch = |name: &str| match arch {
        "x86_64" => name.contains("x86_64") || name.contains("amd64") || name.contains("x64"),
        "aarch64" => name.contains("aarch64") || name.contains("arm64"),
        _ => false,
    };
    candidates.iter().find(|(n, _)| matches_arch(n)).or(candidates.first()).cloned()
}

/// The newest native release, when it is newer than this copy.
fn check() -> Result<Option<Release>, String> {
    // Screenshots and tests: `{ "version": "…", "notes": ["…"] }` instead of the network.
    if let Some(path) = std::env::var_os("CAPITAINE_UPDATE_FIXTURE") {
        let data: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        return Ok(Some(Release {
            version: data["version"].as_str().unwrap_or("9.9.9").into(),
            notes: data["notes"]
                .as_array()
                .map(|n| n.iter().filter_map(Value::as_str).map(String::from).collect())
                .unwrap_or_default(),
            url: "https://github.com/lucas-burlot/Capitaine/releases".into(),
            asset: None,
        }));
    }
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).build();
    let releases: Value = agent
        .get(RELEASES_API)
        .set("User-Agent", "Capitaine")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?
        .into_json()
        .map_err(|e| e.to_string())?;
    let newest = releases
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .filter_map(|r| Some((r, r["tag_name"].as_str()?.strip_prefix(TAG_PREFIX)?.to_string())))
        .max_by_key(|(_, v)| parse_version(v));
    let Some((release, version)) = newest else { return Ok(None) };
    if !is_newer(&version, current_version()) {
        return Ok(None);
    }
    let notes = release["body"]
        .as_str()
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().strip_prefix("- ").map(String::from))
        .take(12)
        .collect();
    Ok(Some(Release {
        version,
        notes,
        url: release["html_url"].as_str().unwrap_or("https://github.com/lucas-burlot/Capitaine/releases").into(),
        asset: pick_asset(release["assets"].as_array().map(Vec::as_slice).unwrap_or(&[])),
    }))
}

/// Downloads the file, reporting progress, and gets it ready to go in: an AppImage replaces the
/// running one, and on macOS the new app is copied beside this one.
fn download(name: &str, url: &str, progress: impl Fn(u8)) -> Result<Prepared, String> {
    let response = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .build()
        .get(url)
        .set("User-Agent", "Capitaine")
        .call()
        .map_err(|e| e.to_string())?;
    let total: Option<u64> = response.header("Content-Length").and_then(|l| l.parse().ok());
    let dir = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("Capitaine").join("updates");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(name);
    let mut file = std::fs::File::create(&target).map_err(|e| e.to_string())?;
    let mut reader = response.into_reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut file, &buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if let Some(total) = total.filter(|t| *t > 0) {
            progress(((done * 100) / total).min(100) as u8);
        }
    }
    drop(file);
    // AppImage: swap the running file for the new one (it's read once at launch).
    if let Some(current) = std::env::var_os("APPIMAGE").filter(|_| name.ends_with(".AppImage")) {
        let current = PathBuf::from(current);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        }
        let staged = current.with_extension("new");
        std::fs::copy(&target, &staged).map_err(|e| e.to_string())?;
        std::fs::rename(&staged, &current).map_err(|e| e.to_string())?;
        return Ok(Prepared::AppImage(current));
    }
    #[cfg(target_os = "linux")]
    if name.ends_with(".deb")
        && let Ok(exe) = std::env::current_exe()
    {
        return Ok(Prepared::Deb { deb: target, exe });
    }
    #[cfg(target_os = "macos")]
    if name.ends_with(".dmg")
        && let Some(bundle) = macos::running_bundle()
    {
        return Ok(match macos::stage(&target, &bundle) {
            Ok(staged) => Prepared::Bundle { staged, bundle, dmg: target },
            Err(error) => {
                log::warn!("update can't be applied in place, opening the installer: {error}");
                Prepared::Installer(target)
            }
        });
    }
    Ok(Prepared::Installer(target))
}

pub struct UpdateCard {
    state: State,
    dismissed: Option<String>,
    _poll: Task<()>,
}

impl UpdateCard {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // Development builds don't update themselves (unless a fixture says what to show).
        let enabled = !cfg!(debug_assertions) || std::env::var_os("CAPITAINE_UPDATE_FIXTURE").is_some();
        let poll = cx.spawn(async move |this, cx| {
            if !enabled {
                return;
            }
            cx.background_executor().timer(FIRST_CHECK).await;
            loop {
                let found = cx.background_executor().spawn(async { check() }).await;
                if this
                    .update(cx, |this, cx| {
                        if let Ok(Some(release)) = found
                            && matches!(this.state, State::Idle)
                            && this.dismissed.as_deref() != Some(release.version.as_str())
                        {
                            this.state = State::Available(release);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(CHECK_EVERY).await;
            }
        });
        Self { state: State::Idle, dismissed: None, _poll: poll }
    }

    #[cfg(feature = "headless")]
    /// The screenshot tool: checks now, without waiting.
    pub fn check_now(&mut self, cx: &mut Context<Self>) {
        if let Ok(Some(release)) = check() {
            self.state = State::Available(release);
            cx.notify();
        }
    }

    /// "Rechercher les mises à jour…": checks now, in the background, and always answers.
    pub fn check_on_demand(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, State::Checking | State::Downloading(..)) {
            return;
        }
        self.state = State::Checking;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async { check() }).await;
            let _ = this.update(cx, |this, cx| {
                this.state = match found {
                    Ok(Some(release)) => State::Available(release),
                    Ok(None) => State::UpToDate,
                    Err(error) => State::CheckFailed(error),
                };
                cx.notify();
            });
            if matches!(this.update(cx, |this, _| this.state.clone()), Ok(State::UpToDate)) {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = this.update(cx, |this, cx| {
                    if this.state == State::UpToDate {
                        this.state = State::Idle;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    #[cfg(feature = "headless")]
    /// The version a card offers, if one does.
    pub fn offered_version(&self) -> Option<String> {
        match &self.state {
            State::Available(r)
            | State::Downloading(r, _)
            | State::Ready(r, _, _)
            | State::Installing(r)
            | State::Failed(r, _) => Some(r.version.clone()),
            _ => None,
        }
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let State::Available(release) = self.state.clone() else { return };
        let Some((name, url)) = release.asset.clone() else {
            // No file for this kind of install: the release page has them all.
            cx.open_url(&release.url);
            return;
        };
        self.state = State::Downloading(release.clone(), 0);
        cx.notify();
        let (tx, rx) = async_channel::unbounded::<u8>();
        cx.spawn(async move |this, cx| {
            while let Ok(percent) = rx.recv().await {
                let r = this.update(cx, |this, cx| {
                    if let State::Downloading(rel, _) = &this.state {
                        this.state = State::Downloading(rel.clone(), percent);
                        cx.notify();
                    }
                });
                if r.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    download(&name, &url, |p| {
                        let _ = tx.try_send(p);
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.state = match result {
                    Ok(prepared) => State::Ready(release, prepared, None),
                    Err(e) => State::Failed(release, e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Restarts into the new version, or opens the installer (exe, a disk image or a package as a fallback).
    fn finish(&mut self, prepared: Prepared, cx: &mut Context<Self>) {
        match prepared {
            Prepared::Installer(path) => cx.open_url(&format!("file://{}", path.display())),
            Prepared::AppImage(path) => {
                // Started once this process is gone, so it reads the session saved on quit.
                #[cfg(target_os = "linux")]
                let started = linux::relaunch_after_exit(std::process::id(), &path).is_ok();
                #[cfg(not(target_os = "linux"))]
                let started = std::process::Command::new(&path).spawn().is_ok();
                if started {
                    cx.quit();
                }
            }
            #[cfg(target_os = "linux")]
            Prepared::Deb { deb, exe } => self.install_deb(deb, exe, cx),
            #[cfg(not(target_os = "linux"))]
            Prepared::Deb { .. } => {}
            #[cfg(target_os = "macos")]
            Prepared::Bundle { staged, bundle, dmg } => match macos::swap_after_exit(&staged, &bundle, &dmg) {
                Ok(()) => cx.quit(),
                Err(error) => {
                    log::warn!("update swap didn't start, opening the installer: {error}");
                    cx.open_url(&format!("file://{}", dmg.display()));
                }
            },
            #[cfg(not(target_os = "macos"))]
            Prepared::Bundle { .. } => {}
        }
    }
}

#[cfg(target_os = "linux")]
impl UpdateCard {
    /// Installs the package behind the password dialog, then restarts into it. Cancelled, the card
    /// offers it again; failed, it falls back to opening the package (the software center).
    fn install_deb(&mut self, deb: PathBuf, exe: PathBuf, cx: &mut Context<Self>) {
        let release = match &self.state {
            State::Ready(release, _, _) => release.clone(),
            _ => return,
        };
        self.state = State::Installing(release.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let path = deb.clone();
            let result = cx.background_executor().spawn(async move { linux::install_deb(&path) }).await;
            let _ = this.update(cx, |this, cx| {
                let prepared = Prepared::Deb { deb: deb.clone(), exe: exe.clone() };
                match result {
                    linux::DebInstall::Installed => match linux::relaunch_after_exit(std::process::id(), &exe) {
                        Ok(()) => return cx.quit(),
                        Err(error) => {
                            this.state = State::Ready(
                                release,
                                prepared,
                                Some(format!(
                                    "Mise à jour installée, mais le redémarrage a échoué ({error}) : relance Capitaine."
                                )),
                            )
                        }
                    },
                    linux::DebInstall::Cancelled => {
                        this.state = State::Ready(release, prepared, Some("Installation annulée.".into()))
                    }
                    linux::DebInstall::Failed(error) => {
                        log::warn!("the package didn't install, opening it instead: {error}");
                        this.state = State::Ready(
                            release,
                            Prepared::Installer(deb),
                            Some(format!("L'installation a échoué : {error}")),
                        )
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for UpdateCard {
    /// At the bottom of the sidebar: the version line (a click checks for updates), and the card of a
    /// newer version once one is found.
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (dot, state) = match &self.state {
            State::Idle => (theme::done(), String::new()),
            State::Checking => (theme::working(), "recherche…".to_string()),
            State::UpToDate => (theme::done(), "à jour".to_string()),
            State::CheckFailed(_) => (theme::danger(), "recherche impossible".to_string()),
            State::Available(r) | State::Downloading(r, _) | State::Ready(r, _, _) | State::Installing(r) => {
                (theme::accent(), format!("{} disponible", r.version))
            }
            State::Failed(r, _) => (theme::danger(), format!("{} : échec", r.version)),
        };
        let failure = match &self.state {
            State::CheckFailed(error) => Some(error.clone()),
            _ => None,
        };
        let line = div()
            .id("update-line")
            .flex()
            .items_center()
            .gap_2()
            .h(px(28.))
            .px(px(10.))
            .rounded(px(8.))
            .cursor_pointer()
            .text_size(px(12.5))
            .text_color(theme::muted())
            .hover(|d| d.bg(theme::panel_2()))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(
                    "Version de Capitaine · clic pour rechercher les mises à jour",
                )
                .build(window, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| this.check_on_demand(cx)))
            .child(div().flex_shrink_0().size(px(7.)).rounded_full().bg(dot))
            .child(div().flex_1().truncate().child(format!("Capitaine {}", current_version())))
            .child(div().flex_shrink_0().child(state));
        let release = match &self.state {
            State::Available(r)
            | State::Downloading(r, _)
            | State::Ready(r, _, _)
            | State::Installing(r)
            | State::Failed(r, _) => Some(r.clone()),
            _ => None,
        };
        let Some(release) = release else {
            return div()
                .flex()
                .flex_col()
                .gap_1()
                .child(line)
                .when_some(failure, |d, error| {
                    d.child(div().px(px(10.)).text_size(px(11.5)).text_color(theme::danger_text()).child(error))
                })
                .into_any_element();
        };
        let pill = |id: &'static str, label: String, primary: bool| {
            div()
                .id(id)
                .flex()
                .items_center()
                .h(px(26.))
                .px(px(10.))
                .rounded_full()
                .cursor_pointer()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .map(|d| {
                    if primary {
                        d.bg(theme::accent()).text_color(theme::on_accent()).hover(|d| d.bg(theme::accent_hover()))
                    } else {
                        d.border_1()
                            .border_color(theme::control())
                            .text_color(theme::fg())
                            .hover(|d| d.bg(theme::panel_2()))
                    }
                })
                .child(label)
        };
        let actions = match self.state.clone() {
            State::Available(r) => div()
                .flex()
                .flex_wrap()
                .gap_1p5()
                .child(
                    pill(
                        "update-install",
                        if r.asset.is_some() { "Installer".into() } else { "Télécharger".into() },
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.install(cx))),
                )
                .child(pill("update-later", "Plus tard".into(), false).on_click(cx.listener(|this, _, _, cx| {
                    if let State::Available(r) = &this.state {
                        this.dismissed = Some(r.version.clone());
                    }
                    this.state = State::Idle;
                    cx.notify();
                }))),
            State::Downloading(_, percent) => div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div().text_size(px(12.)).text_color(theme::muted()).child(format!("Téléchargement… {percent} %")),
                )
                .child(
                    div()
                        .h(px(5.))
                        .rounded_full()
                        .bg(theme::line())
                        .child(div().h_full().rounded_full().bg(theme::accent()).w(relative(percent as f32 / 100.))),
                ),
            State::Ready(_, prepared, note) => div()
                .flex()
                .flex_col()
                .gap_2()
                .when_some(note, |d, note| {
                    d.child(div().text_size(px(12.)).text_color(theme::danger_text()).child(note))
                })
                .child(
                    pill(
                        "update-finish",
                        match prepared {
                            Prepared::Deb { .. } => "Installer et redémarrer".into(),
                            _ if prepared.restarts() => "Redémarrer pour mettre à jour".into(),
                            _ => "Ouvrir l’installeur".into(),
                        },
                        true,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.finish(prepared.clone(), cx))),
                ),
            State::Installing(_) => div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(12.))
                .text_color(theme::muted())
                .child(gpui_kit::component::spinner::Spinner::new())
                .child("Installation… valide avec ton mot de passe."),
            State::Failed(r, error) => {
                let url = r.url.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::danger_text())
                            .child(format!("Échec du téléchargement : {error}")),
                    )
                    .child(
                        pill("update-page", "Ouvrir la page de la version".into(), false)
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    )
            }
            _ => div(),
        };
        let url = release.url.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p(px(10.))
            .rounded(px(10.))
            .bg(theme::tint(theme::accent(), 0.09))
            .border_1()
            .border_color(theme::tint(theme::accent(), 0.3))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("Capitaine {} est disponible", release.version)),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(theme::muted())
                            .child(format!("Tu as la version {}", current_version())),
                    ),
            )
            .when(!release.notes.is_empty(), |d| {
                d.child(div().flex().flex_col().gap_1().text_size(px(12.5)).children(release.notes.iter().take(4).map(
                    |n| {
                        div()
                            .flex()
                            .gap_2()
                            .child(div().flex_shrink_0().mt(px(7.)).size(px(5.)).rounded_full().bg(theme::accent()))
                            .child(div().flex_1().min_w_0().child(n.clone()))
                    },
                )))
            })
            .child(
                div()
                    .id("update-notes")
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(theme::accent())
                    .hover(|d| d.underline())
                    .child("Toutes les nouveautés")
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            )
            .child(actions)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }
}
