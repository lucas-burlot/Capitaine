//! What covers the terminals from the sidebar's bottom buttons (Skills et agents, Docker), and the
//! Claude quota line at the bottom of the window.

pub mod docker;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use agents::config::{self as claude_config, Item, Kind, Meta};
use agents::usage::{self, Usage, UsageStatus};
use docker::{Container, ListResult};
use ui::{icons, theme};

pub enum PageEvent {
    OpenFile(PathBuf),
    /// A shell inside a container, in a new terminal tab.
    ContainerShell {
        command: String,
        title: String,
    },
}

fn local_time(epoch: i64) -> String {
    // Local hours: the offset is the one of the machine (read from `date` once).
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let offset = *OFFSET.get_or_init(|| {
        std::process::Command::new("date")
            .arg("+%z")
            .output()
            .ok()
            .and_then(|o| {
                let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                let sign = if s.starts_with('-') { -1 } else { 1 };
                let digits = s.trim_start_matches(['+', '-']);
                let (h, m) = (digits.get(..2)?.parse::<i64>().ok()?, digits.get(2..4)?.parse::<i64>().ok()?);
                Some(sign * (h * 3600 + m * 60))
            })
            .unwrap_or(0)
    });
    let t = epoch + offset;
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
            + offset;
    let (h, m) = ((t.rem_euclid(86_400)) / 3600, (t.rem_euclid(86_400) % 3600) / 60);
    let days = t.div_euclid(86_400) - now.div_euclid(86_400);
    match days {
        0 => format!("{h:02}:{m:02}"),
        1 => format!("demain {h:02}:{m:02}"),
        d => format!("dans {d} j"),
    }
}

// ---- Quota ----------------------------------------------------------------------------------

pub struct UsageFooter {
    usage: Option<Usage>,
    loading: bool,
    _poll: Task<()>,
}

const USAGE_POLL: Duration = Duration::from_secs(120);

impl UsageFooter {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let poll = cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(USAGE_POLL).await;
            }
        });
        Self { usage: None, loading: false, _poll: poll }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        cx.spawn(async move |this, cx| {
            let next = cx.background_executor().spawn(async { usage::fetch() }).await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.usage = Some(usage::merge(this.usage.as_ref(), next));
                cx.notify();
            });
        })
        .detach();
    }
}

fn meter(window: &usage::Window) -> Div {
    let pct = window.used_percent;
    let color = if pct >= 90. {
        theme::danger()
    } else if pct >= 70. {
        theme::waiting()
    } else {
        theme::accent()
    };
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .child(div().text_color(theme::muted()).child(window.label.clone()))
        .child(
            div()
                .w(px(56.))
                .h(px(4.))
                .rounded_full()
                .bg(theme::line())
                .child(div().h_full().rounded_full().bg(color).w(relative((pct / 100.) as f32))),
        )
        .child(div().text_color(theme::fg()).child(format!("{} %", pct.round())))
        .when_some(window.resets_at, |d, t| {
            d.child(div().text_color(theme::faint()).child(format!("· {}", local_time(t))))
        })
}

impl Render for UsageFooter {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let note = self.usage.as_ref().and_then(|u| match u.status {
            UsageStatus::Ok => None,
            UsageStatus::NoCredentials => Some("Quota : connecte Claude Code (lance `claude`)".to_string()),
            UsageStatus::Expired => {
                Some("Quota : la connexion de Claude Code est à renouveler (lance `claude`)".to_string())
            }
            UsageStatus::RateLimited => Some("Quota : trop de requêtes, nouvel essai bientôt".to_string()),
            UsageStatus::Error => {
                Some(format!("Quota indisponible{}", u.error.as_ref().map(|e| format!(" : {e}")).unwrap_or_default()))
            }
        });
        let windows: Vec<usage::Window> = self
            .usage
            .as_ref()
            .map(|u| u.session.iter().chain(u.weekly.iter()).chain(u.weekly_by_model.iter()).cloned().collect())
            .unwrap_or_default();
        div()
            .id("usage-footer")
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_4()
            .h(px(24.))
            .px_3()
            .border_t_1()
            .border_color(theme::line())
            .bg(theme::panel())
            .text_size(px(11.))
            .cursor_pointer()
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Quota de ton abonnement Claude · clic pour rafraîchir")
                    .build(window, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
            .child(icons::icon("chart-pie").size(px(11.)).text_color(theme::faint()))
            .children(windows.iter().map(meter))
            .when_some(self.usage.as_ref().and_then(|u| u.extra_usage_percent), |d, p| {
                d.child(div().text_color(theme::muted()).child(format!("Usage supplémentaire {} %", p.round())))
            })
            .when_some(note, |d, n| d.child(div().text_color(theme::faint()).child(n)))
            .when(self.usage.is_none(), |d| d.child(div().text_color(theme::faint()).child("Quota Claude…")))
    }
}

// ---- Skills et agents -------------------------------------------------------------------------

pub struct ClaudeConfigPage {
    project_root: String,
    items: Option<Vec<Item>>,
    filter: Entity<InputState>,
    _subscription: Subscription,
}

impl EventEmitter<PageEvent> for ClaudeConfigPage {}

impl ClaudeConfigPage {
    pub fn new(project_root: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filtrer par nom ou description…"));
        let subscription = cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify());
        let mut this = Self { project_root, items: None, filter, _subscription: subscription };
        this.reload(cx);
        this
    }

    /// Read again each time the page is shown: skills and plugins change outside the app.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let root = self.project_root.clone();
        cx.spawn(async move |this, cx| {
            let items = cx.background_executor().spawn(async move { claude_config::list(Some(&root)) }).await;
            let _ = this.update(cx, |this, cx| {
                this.items = Some(items);
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ClaudeConfigPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.filter.read(cx).value().trim().to_lowercase();
        let mut groups: BTreeMap<Kind, Vec<Item>> = BTreeMap::new();
        for item in self.items.iter().flatten() {
            let matches = query.is_empty()
                || item.name.to_lowercase().contains(&query)
                || item.description.as_ref().is_some_and(|d| d.to_lowercase().contains(&query));
            if matches {
                groups.entry(item.kind).or_default().push(item.clone());
            }
        }
        let home = store::paths::home_dir();
        div()
            .id("claude-config")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_6()
                    .pt_5()
                    .pb_3()
                    .border_b_1()
                    .border_color(theme::line())
                    .child(div().flex().items_center().gap_2().child(icons::icon("sparkles").size(px(16.)).text_color(theme::accent())).child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("Skills et agents")))
                    .child(div().text_size(px(12.)).text_color(theme::muted()).child("Ce que Claude Code charge pour ce projet : ses fichiers, ceux de ~/.claude et ceux de tes plugins. Clic pour ouvrir le fichier."))
                    .child(div().max_w(px(420.)).child(Input::new(&self.filter).small())),
            )
            .child(
                div()
                    .id("claude-config-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .py_4()
                    .when(self.items.is_none(), |d| d.child(Spinner::new()))
                    .when(self.items.as_ref().is_some_and(|i| i.is_empty()), |d| d.child(div().text_size(px(13.)).text_color(theme::muted()).child("Aucun skill, agent, command, rule ni CLAUDE.md pour ce projet.")))
                    .children(groups.into_iter().map(|(kind, items)| {
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .mb_5()
                            .child(div().flex().items_center().gap_2().mb_1().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(kind.label().to_uppercase()).child(div().rounded_full().bg(theme::line()).px_1p5().text_size(px(10.)).child(items.len().to_string())))
                            .children(items.into_iter().map(|item| {
                                let path = item.path.clone();
                                let shown_path = path.strip_prefix(&home).map(|p| format!("~/{}", p.display())).unwrap_or_else(|_| path.display().to_string());
                                let meta: Vec<String> = item
                                    .meta
                                    .iter()
                                    .map(|(k, v)| match v {
                                        Meta::Text(t) => format!("{k}: {t}"),
                                        Meta::List(l) => format!("{k}: {}", l.join(", ")),
                                    })
                                    .collect();
                                div()
                                    .id(SharedString::from(format!("config-{}", item.path.display())))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(theme::line())
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme::panel_2()))
                                    .when(item.disabled, |d| d.opacity(0.5))
                                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(PageEvent::OpenFile(path.clone()))))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(div().font_family(theme::mono_family()).text_size(px(13.)).text_color(theme::fg()).child(item.name.clone()))
                                            .child(div().rounded_sm().px_1p5().bg(theme::panel_2()).text_size(px(10.)).text_color(theme::muted()).child(item.scope.label()))
                                            .when_some(item.plugin.clone(), |d, p| d.child(div().text_size(px(11.)).text_color(theme::faint()).child(p)))
                                            .when(item.disabled, |d| d.child(div().text_size(px(11.)).text_color(theme::waiting()).child("désactivé"))),
                                    )
                                    .when_some(item.description.clone(), |d, desc| d.child(div().text_size(px(12.)).text_color(theme::muted()).line_clamp(3).child(desc)))
                                    .when_some(item.paths.clone(), |d, p| d.child(div().text_size(px(11.)).text_color(theme::faint()).child(format!("Limité à : {}", p.join(", ")))))
                                    .when(!meta.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(theme::faint()).child(meta.join(" · "))))
                                    .child(div().font_family(theme::mono_family()).text_size(px(10.)).text_color(theme::faint()).child(shown_path))
                            }))
                    })),
            )
    }
}

// ---- Docker -------------------------------------------------------------------------------------

pub struct DockerPage {
    project_path: String,
    result: Option<ListResult>,
    busy: Option<String>,
    error: Option<String>,
    logs: Option<(String, String)>,
    visible: bool,
    _poll: Task<()>,
}

impl EventEmitter<PageEvent> for DockerPage {}

const DOCKER_POLL: Duration = Duration::from_secs(3);

impl DockerPage {
    pub fn new(project_path: String, cx: &mut Context<Self>) -> Self {
        let poll = cx.spawn(async move |this, cx| {
            loop {
                let visible = this.update(cx, |this, _| this.visible).unwrap_or(false);
                if visible && this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(DOCKER_POLL).await;
            }
        });
        Self { project_path, result: None, busy: None, error: None, logs: None, visible: false, _poll: poll }
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if visible && !self.visible {
            self.refresh(cx);
        }
        self.visible = visible;
    }

    pub fn set_project(&mut self, project_path: String, cx: &mut Context<Self>) {
        if self.project_path != project_path {
            self.project_path = project_path;
            cx.notify();
        }
    }

    pub fn running_for(&self, project_path: &str) -> usize {
        match &self.result {
            Some(ListResult::Ok(list)) => {
                list.iter().filter(|c| c.state == "running" && c.belongs_to(project_path)).count()
            }
            _ => 0,
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let logs_of = self.logs.as_ref().map(|(id, _)| id.clone());
        cx.spawn(async move |this, cx| {
            let (result, logs) = cx
                .background_executor()
                .spawn(async move {
                    let logs = logs_of.and_then(|id| docker::logs(&id, 200).ok().map(|text| (id, text)));
                    (docker::list(), logs)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.result = Some(result);
                if let Some(logs) = logs
                    && this.logs.as_ref().is_some_and(|(id, _)| *id == logs.0)
                {
                    this.logs = Some(logs);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn act(&mut self, id: String, action: &'static str, cx: &mut Context<Self>) {
        self.busy = Some(id.clone());
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { docker::action(&id, action) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                if let Err(e) = result {
                    this.error = Some(e);
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn render_container(&self, c: &Container, cx: &mut Context<Self>) -> Stateful<Div> {
        let running = c.state == "running";
        let color = match (c.state.as_str(), c.health.as_deref()) {
            ("running", Some("unhealthy")) => theme::danger(),
            ("running", Some("starting")) => theme::waiting(),
            ("running", _) => theme::done(),
            ("paused" | "restarting", _) => theme::waiting(),
            _ => theme::faint(),
        };
        let busy = self.busy.as_deref() == Some(c.id.as_str());
        let (id1, id2, id3) = (c.id.clone(), c.id.clone(), c.id.clone());
        let name = c.name.clone();
        let logs_open = self.logs.as_ref().is_some_and(|(id, _)| *id == c.id);
        let button = |id: String, label: &'static str| {
            div()
                .id(SharedString::from(id))
                .px_2()
                .py(px(2.))
                .rounded_md()
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(theme::muted())
                .hover(|d| d.bg(theme::line()).text_color(theme::fg()))
                .child(label)
        };
        div()
            .id(SharedString::from(format!("container-{}", c.id)))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(if logs_open { theme::accent().opacity(0.5) } else { theme::line() })
            .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(color))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(c.compose_service.clone().unwrap_or_else(|| c.name.clone())),
                            )
                            .child(
                                div().truncate().text_size(px(11.)).text_color(theme::faint()).child(c.image.clone()),
                            ),
                    )
                    .child(div().truncate().text_size(px(11.)).text_color(theme::muted()).child(c.status.clone()))
                    .child(div().flex().flex_wrap().gap_1().children(
                        c.ports.iter().filter_map(|p| p.host.map(|host| (host, p.container))).map(|(host, inner)| {
                            div()
                                .id(SharedString::from(format!("port-{}-{host}", c.id)))
                                .px_1p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .bg(theme::panel_2())
                                .text_size(px(11.))
                                .text_color(theme::working())
                                .hover(|d| d.bg(theme::line()))
                                .child(format!("localhost:{host} → {inner}"))
                                .on_click(move |_, _, cx| cx.open_url(&format!("http://localhost:{host}")))
                        }),
                    )),
            )
            .when(busy, |d| d.child(Spinner::new().xsmall()))
            .when(!busy, |d| {
                d.when(running, |d| {
                    d.child(button(format!("shell-{}", c.id), "Shell").on_click(cx.listener(move |_, _, _, cx| {
                        if let Some(command) = docker::shell_command(&name) {
                            cx.emit(PageEvent::ContainerShell { command, title: name.clone() });
                        }
                    })))
                    .child(
                        button(format!("restart-{}", c.id), "Redémarrer")
                            .on_click(cx.listener(move |this, _, _, cx| this.act(id1.clone(), "restart", cx))),
                    )
                    .child(
                        button(format!("stop-{}", c.id), "Arrêter")
                            .on_click(cx.listener(move |this, _, _, cx| this.act(id2.clone(), "stop", cx))),
                    )
                })
                .when(!running, |d| {
                    d.child(
                        button(format!("start-{}", c.id), "Démarrer")
                            .on_click(cx.listener(move |this, _, _, cx| this.act(id3.clone(), "start", cx))),
                    )
                })
                .child(
                    button(format!("logs-{}", c.id), if logs_open { "Masquer les logs" } else { "Logs" }).on_click(
                        cx.listener({
                            let id = c.id.clone();
                            move |this, _, _, cx| {
                                this.logs = if this.logs.as_ref().is_some_and(|(open, _)| *open == id) {
                                    None
                                } else {
                                    Some((id.clone(), "Chargement…".into()))
                                };
                                this.refresh(cx);
                                cx.notify();
                            }
                        }),
                    ),
                )
            })
    }
}

impl Render for DockerPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.result {
            None => div().child(Spinner::new()).into_any_element(),
            Some(ListResult::Missing) => div().text_size(px(13.)).text_color(theme::muted()).child("La commande docker est introuvable : installe Docker (ou Colima, OrbStack…) pour voir tes conteneurs ici.").into_any_element(),
            Some(ListResult::Daemon(message)) => div().flex().flex_col().gap_1().text_size(px(13.)).text_color(theme::muted()).child("Docker ne répond pas : le moteur est peut-être arrêté.").child(div().font_family(theme::mono_family()).text_size(px(11.)).text_color(theme::faint()).child(message.clone())).into_any_element(),
            Some(ListResult::Ok(list)) => {
                let (mine, others): (Vec<Container>, Vec<Container>) = list.iter().cloned().partition(|c| c.belongs_to(&self.project_path));
                let section = |title: &str, items: Vec<Container>, this: &Self, cx: &mut Context<Self>| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .mb_5()
                        .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(format!("{} · {}", title.to_uppercase(), items.len())))
                        .children(items.iter().map(|c| this.render_container(c, cx)).collect::<Vec<_>>())
                };
                let mut d = div().flex().flex_col();
                if list.is_empty() {
                    d = d.child(div().text_size(px(13.)).text_color(theme::muted()).child("Aucun conteneur sur cette machine."));
                }
                if !mine.is_empty() {
                    d = d.child(section("Ce projet", mine, self, cx));
                }
                if !others.is_empty() {
                    d = d.child(section("Autres conteneurs", others, self, cx));
                }
                d.into_any_element()
            }
        };
        div()
            .id("docker")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_6()
                    .pt_5()
                    .pb_3()
                    .border_b_1()
                    .border_color(theme::line())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icons::icon("container").size(px(16.)).text_color(theme::accent()))
                            .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("Docker")),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::muted())
                            .child("Les conteneurs de la machine, ceux du projet en premier."),
                    ),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .mx_6()
                        .mt_3()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(theme::danger().opacity(0.08))
                        .text_size(px(12.))
                        .text_color(theme::danger_text())
                        .child(e),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(div().id("docker-list").flex_1().min_w_0().overflow_y_scroll().px_6().py_4().child(body))
                    .when_some(self.logs.clone(), |d, (_, text)| {
                        d.child(
                            div()
                                .id("docker-logs")
                                .w(relative(0.45))
                                .h_full()
                                .overflow_y_scroll()
                                .border_l_1()
                                .border_color(theme::line())
                                .bg(theme::panel())
                                .px_3()
                                .py_2()
                                .font_family(theme::mono_family())
                                .text_size(px(11.))
                                .text_color(theme::fg())
                                .children(
                                    text.lines()
                                        .rev()
                                        .take(400)
                                        .collect::<Vec<_>>()
                                        .into_iter()
                                        .rev()
                                        .map(|l| div().child(l.to_string())),
                                ),
                        )
                    }),
            )
    }
}
