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

use agents::config::{self as claude_config, Item, Kind, Meta, Scope};
use agents::cost::{self, Estimate, Spend};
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

/// The machine's offset from UTC, in seconds (read from `date` once).
fn local_offset() -> i64 {
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| {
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
    })
}

/// `3 nov.`, or `3 nov. 2025` another year, in local time.
fn local_date(epoch: i64) -> String {
    const MONTHS: [&str; 12] =
        ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
    // Civil date from days (Howard Hinnant's algorithm).
    let civil = |epoch: i64| {
        let z = (epoch + local_offset()).div_euclid(86_400) + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        (yoe + era * 400 + i64::from(month <= 2), month, day)
    };
    let (year, month, day) = civil(epoch);
    let month = MONTHS[(month - 1) as usize];
    if year == civil(cost::now()).0 { format!("{day} {month}") } else { format!("{day} {month} {year}") }
}

fn local_time(epoch: i64) -> String {
    // Local hours: the offset is the one of the machine.
    let offset = local_offset();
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

/// The Claude quota, at the bottom of the sidebar: the session and the week, and every window in a
/// popover on click, with what it would have cost at API prices.
pub struct UsageFooter {
    usage: Option<Usage>,
    /// Priced while the popover is open: reading the transcripts is only worth it then.
    cost: Option<Estimate>,
    loading: bool,
    open: bool,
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
        Self { usage: None, cost: None, loading: false, open: false, _poll: poll }
    }

    /// Opens the popover, as a click on the card does, and reads the quota again.
    pub fn open_detail(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        self.refresh(cx);
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        cx.spawn(async move |this, cx| {
            let next = cx.background_executor().spawn(async { usage::fetch() }).await;
            let windows = this
                .update(cx, |this, cx| {
                    this.usage = Some(usage::merge(this.usage.as_ref(), next));
                    cx.notify();
                    this.open.then(|| cost_windows(this.usage.as_ref()))
                })
                .ok()
                .flatten();
            let estimate = match windows {
                Some((session, week)) => {
                    Some(cx.background_executor().spawn(async move { cost::estimate(session, week) }).await)
                }
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                if estimate.is_some() {
                    this.cost = estimate;
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// When the current session and week started (seconds since the epoch), from when they reset. No
/// session when none is running; without a reading, the last seven days.
fn cost_windows(usage: Option<&Usage>) -> (Option<i64>, i64) {
    let now = cost::now();
    let reset = |w: Option<&usage::Window>| w.and_then(|w| w.resets_at).filter(|t| *t > now);
    let session = reset(usage.and_then(|u| u.session.as_ref())).map(|t| t - 5 * 3600);
    let week = reset(usage.and_then(|u| u.weekly.as_ref())).map_or(now - 7 * 86_400, |t| t - 7 * 86_400);
    (session, week)
}

/// `12,40 $`, `1 240 $`.
fn dollars(usd: f64) -> String {
    if usd < 100. {
        return format!("{}\u{a0}$", format!("{usd:.2}").replace('.', ","));
    }
    let digits = format!("{}", usd.round() as u64);
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    format!("{out}\u{a0}$")
}

/// Under a window: the whole of it at this pace, at API prices.
fn projection(spend: &Spend, window: &usage::Window) -> Option<String> {
    cost::full_window(spend.usd, window.used_percent).map(|full| format!("quota entier ≈ {}", dollars(full)))
}

/// One color per model, the most expensive first.
fn series_color(index: usize) -> Hsla {
    match index {
        0 => theme::accent(),
        1 => theme::working(),
        2 => theme::done(),
        3 => theme::muted(),
        _ => theme::faint(),
    }
}

/// One figure of the cost section: what a window cost.
fn cost_tile(label: String, spend: Option<&Spend>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.))
        .px(px(10.))
        .py(px(8.))
        .rounded(px(8.))
        .bg(theme::panel_2())
        .child(div().text_size(px(11.)).text_color(theme::muted()).truncate().child(label))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if spend.is_some() { theme::fg() } else { theme::faint() })
                .child(spend.map_or_else(|| "—".to_string(), |s| dollars(s.usd))),
        )
}

/// What Claude Code used on this machine, at API prices: the session, the week and everything
/// still on disk, then the models that made up that total.
fn cost_section(estimate: &Estimate) -> Div {
    let total = &estimate.total;
    let scope =
        estimate.since.map_or_else(|| "sur cet ordi".to_string(), |t| format!("cet ordi, depuis le {}", local_date(t)));
    let share = |usd: f64| if total.usd > 0. { usd / total.usd } else { 0. };
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .pt_3()
        .border_t_1()
        .border_color(theme::line())
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::muted())
                        .child("ÉQUIVALENT AU TARIF API"),
                )
                .child(div().text_size(px(11.)).text_color(theme::faint()).child(scope)),
        )
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(cost_tile("Session".into(), estimate.session.as_ref()))
                .child(cost_tile("Semaine".into(), Some(&estimate.weekly)))
                .child(cost_tile("Total".into(), Some(total))),
        )
        .when(!total.by_model.is_empty(), |d| {
            d.child(div().flex().gap(px(2.)).h(px(6.)).rounded_full().overflow_hidden().children(
                total.by_model.iter().enumerate().map(|(i, (_, usd))| {
                    div().h_full().min_w(px(3.)).w(relative(share(*usd) as f32)).bg(series_color(i))
                }),
            ))
            .child(div().flex().flex_col().gap(px(5.)).children(total.by_model.iter().enumerate().map(
                |(i, (model, usd))| {
                    let percent = share(*usd) * 100.;
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(12.5))
                        .child(div().flex_shrink_0().size(px(8.)).rounded(px(2.)).bg(series_color(i)))
                        .child(div().flex_1().truncate().child(model.clone()))
                        .child(div().text_size(px(11.5)).text_color(theme::muted()).child(if percent < 1. {
                            "< 1 %".to_string()
                        } else {
                            format!("{} %", percent.round())
                        }))
                        .child(div().flex_shrink_0().w(px(72.)).text_right().child(dollars(*usd)))
                },
            )))
        })
}

fn meter_color(pct: f64) -> Hsla {
    if pct >= 90. {
        theme::danger()
    } else if pct >= 70. {
        theme::waiting()
    } else {
        theme::accent()
    }
}

fn bar(pct: f64) -> Div {
    div()
        .flex_1()
        .h(px(5.))
        .rounded_full()
        .bg(theme::line())
        .overflow_hidden()
        .child(div().h_full().rounded_full().bg(meter_color(pct)).w(relative((pct / 100.).clamp(0., 1.) as f32)))
}

/// One row of the card: its label, the bar and the percentage.
fn meter(window: &usage::Window) -> Div {
    let pct = window.used_percent;
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_size(px(12.5))
        .child(div().flex_shrink_0().w(px(82.)).truncate().text_color(theme::muted()).child(window.label.clone()))
        .child(bar(pct))
        .child(
            div().flex_shrink_0().w(px(38.)).text_right().text_color(theme::fg()).child(format!("{} %", pct.round())),
        )
}

/// One window in the popover: label and percentage, the bar, when it resets, its projected cost.
fn meter_detail(window: &usage::Window, cost: Option<String>) -> Div {
    let pct = window.used_percent;
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .text_size(px(13.))
                .child(div().flex_1().child(window.label.clone()))
                .child(format!("{} %", pct.round())),
        )
        .child(div().flex().child(bar(pct)))
        .when(window.resets_at.is_some() || cost.is_some(), |d| {
            d.child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child(
                        div().flex_1().children(window.resets_at.map(|t| format!("remise à zéro {}", local_time(t)))),
                    )
                    .children(cost),
            )
        })
}

impl Render for UsageFooter {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let note = self.usage.as_ref().and_then(|u| match u.status {
            UsageStatus::Ok => None,
            UsageStatus::NoCredentials => {
                Some("Connecte Claude Code (lance `claude`) pour voir ton quota.".to_string())
            }
            UsageStatus::Expired => Some("La connexion de Claude Code est à renouveler (lance `claude`).".to_string()),
            UsageStatus::RateLimited => Some("Trop de requêtes, nouvel essai bientôt.".to_string()),
            UsageStatus::Error => {
                Some(format!("Quota indisponible{}", u.error.as_ref().map(|e| format!(" : {e}")).unwrap_or_default()))
            }
        });
        let main: Vec<usage::Window> =
            self.usage.as_ref().map(|u| u.session.iter().chain(u.weekly.iter()).cloned().collect()).unwrap_or_default();
        let estimate = self.cost.as_ref();
        let all: Vec<(usage::Window, Option<String>)> = self
            .usage
            .as_ref()
            .map(|u| {
                let session = u.session.iter().map(|w| (w, estimate.and_then(|e| e.session.as_ref())));
                let weekly = u.weekly.iter().map(|w| (w, estimate.map(|e| &e.weekly)));
                let by_model = u.weekly_by_model.iter().map(|w| (w, None));
                session
                    .chain(weekly)
                    .chain(by_model)
                    .map(|(w, spend)| (w.clone(), spend.and_then(|s| projection(s, w))))
                    .collect()
            })
            .unwrap_or_default();
        let resets = self.usage.as_ref().and_then(|u| u.session.as_ref()).and_then(|w| w.resets_at);
        let extra = self.usage.as_ref().and_then(|u| u.extra_usage_percent);
        let open = self.open;

        let popover = open.then(|| {
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .offset(point(px(-10.), px(-16.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .id("usage-popover")
                            .occlude()
                            .w(px(328.))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .p(px(14.))
                            .rounded(px(12.))
                            .bg(theme::surface())
                            .border_1()
                            .border_color(theme::line_strong())
                            .shadow_lg()
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.open = false;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Quota de ton abonnement Claude"),
                                    )
                                    .child(
                                        div()
                                            .id("usage-refresh")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(24.))
                                            .rounded(px(6.))
                                            .cursor_pointer()
                                            .text_color(theme::muted())
                                            .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
                                            .tooltip(|window, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new("Rafraîchir le quota")
                                                    .build(window, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
                                            .child(if self.loading {
                                                Spinner::new().xsmall().into_any_element()
                                            } else {
                                                icons::icon("refresh-cw").size(px(14.)).into_any_element()
                                            }),
                                    ),
                            )
                            .children(all.into_iter().map(|(w, cost)| meter_detail(&w, cost)))
                            .when_some(extra, |d, p| {
                                d.child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(theme::muted())
                                        .child(format!("Usage supplémentaire {} %", p.round())),
                                )
                            })
                            .when_some(note.clone(), |d, n| {
                                d.child(div().text_size(px(12.5)).text_color(theme::waiting()).child(n))
                            })
                            .children(estimate.map(cost_section))
                            .child(
                                div().text_size(px(11.5)).text_color(theme::muted()).text_color(theme::faint()).child(
                                    if estimate.is_some() {
                                        "Quota lu avec la connexion de Claude Code. Coûts calculés ici, d'après \
                                         les sessions Claude Code de cet ordi : claude.ai et tes autres \
                                         appareils n'y figurent pas."
                                    } else {
                                        "Lu avec la connexion de Claude Code, envoyé nulle part ailleurs."
                                    },
                                ),
                            ),
                    ),
            )
            .with_priority(2)
        });

        div()
            .id("usage-card")
            .flex()
            .flex_col()
            .gap(px(7.))
            .px(px(10.))
            .py_2()
            .rounded(px(10.))
            .cursor_pointer()
            .when(open, |d| d.bg(theme::panel_2()))
            .hover(|d| d.bg(theme::panel_2()))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Quota de ton abonnement Claude · clic pour le détail")
                    .build(window, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.open = !this.open;
                if this.open {
                    this.refresh(cx);
                }
                cx.notify();
            }))
            .children(popover)
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::muted())
                            .child("QUOTA CLAUDE"),
                    )
                    .when_some(resets, |d, t| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme::muted())
                                .child(format!("remise à zéro {}", local_time(t))),
                        )
                    }),
            )
            .children(main.iter().map(meter))
            .when(main.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::faint())
                        .child(note.clone().unwrap_or_else(|| "Lecture du quota…".to_string())),
                )
            })
    }
}

// ---- Skills et agents -------------------------------------------------------------------------

pub struct ClaudeConfigPage {
    project_root: String,
    items: Option<Vec<Item>>,
    filter: Entity<InputState>,
    /// The kind picked above the list; None: all of them.
    kind: Option<Kind>,
    _subscription: Subscription,
}

impl EventEmitter<PageEvent> for ClaudeConfigPage {}

impl ClaudeConfigPage {
    pub fn new(project_root: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filtrer par nom ou description…"));
        let subscription = cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify());
        let mut this = Self { project_root, items: None, filter, kind: None, _subscription: subscription };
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

/// How wide the pages over the tabs read.
const PAGE_WIDTH: f32 = 1080.;

/// A kind's icon and color, on its cards and in the filter.
fn kind_look(kind: Kind) -> (&'static str, Hsla) {
    match kind {
        Kind::Skill => ("sparkles", theme::accent()),
        Kind::Agent => ("bot", theme::working()),
        Kind::Command => ("square-slash", theme::done()),
        Kind::Rule => ("list-checks", theme::waiting()),
        Kind::Memory => ("book-open", theme::muted()),
    }
}

fn scope_color(scope: Scope) -> Hsla {
    match scope {
        Scope::Project => theme::accent(),
        Scope::User => theme::muted(),
        Scope::Plugin => theme::working(),
    }
}

/// A filter above a list: its label and how many it keeps, tinted when it's the one picked.
fn filter_chip(id: impl Into<ElementId>, label: &str, count: usize, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .px_2p5()
        .py(px(4.))
        .rounded_full()
        .border_1()
        .cursor_pointer()
        .text_size(px(12.))
        .map(|d| {
            if on {
                d.border_color(theme::accent().opacity(0.5))
                    .bg(theme::accent().opacity(0.12))
                    .text_color(theme::accent())
            } else {
                d.border_color(theme::line())
                    .text_color(theme::muted())
                    .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
            }
        })
        .child(label.to_string())
        .child(div().text_size(px(11.)).opacity(0.7).child(count.to_string()))
}

/// A skill, agent, command, rule or CLAUDE.md: what it is, where it comes from, its front matter.
fn config_card(item: Item, home: &std::path::Path, cx: &mut Context<ClaudeConfigPage>) -> Stateful<Div> {
    let (icon, color) = kind_look(item.kind);
    let path = item.path.clone();
    let shown_path =
        path.strip_prefix(home).map(|p| format!("~/{}", p.display())).unwrap_or_else(|_| path.display().to_string());
    let mut meta: Vec<(String, String)> = item
        .meta
        .iter()
        .map(|(k, v)| {
            let value = match v {
                Meta::Text(t) => t.clone(),
                Meta::List(l) => l.join(", "),
            };
            (k.clone(), value)
        })
        .collect();
    if let Some(paths) = &item.paths {
        meta.insert(0, ("limité à".into(), paths.join(", ")));
    }
    const SHOWN: usize = 5;
    let hidden = meta.len().saturating_sub(SHOWN);
    div()
        .id(SharedString::from(format!("config-{}", item.path.display())))
        .group("config-card")
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(theme::line())
        .bg(theme::panel())
        .cursor_pointer()
        .hover(|d| d.border_color(theme::faint()).bg(theme::panel_2()))
        .when(item.disabled, |d| d.opacity(0.55))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(PageEvent::OpenFile(path.clone()))))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .child(ui::widgets::icon_tile(icon, color, 28.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .font_family(theme::mono_family())
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::fg())
                                .child(item.name.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(ui::widgets::badge(item.scope.label(), scope_color(item.scope)))
                                .when_some(item.plugin.clone(), |d, p| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .min_w_0()
                                            .text_size(px(11.))
                                            .text_color(theme::faint())
                                            .child(icons::icon("plug").size(px(11.)).text_color(theme::faint()))
                                            .child(div().truncate().child(p)),
                                    )
                                })
                                .when(item.disabled, |d| d.child(ui::widgets::badge("désactivé", theme::waiting()))),
                        ),
                )
                .child(
                    div()
                        .opacity(0.)
                        .group_hover("config-card", |s| s.opacity(1.))
                        .child(icons::icon("arrow-up-right").size(px(14.)).text_color(theme::accent())),
                ),
        )
        .when_some(item.description.clone(), |d, desc| {
            d.child(div().text_size(px(12.)).line_height(px(17.)).text_color(theme::muted()).line_clamp(2).child(desc))
        })
        .when(!meta.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(meta.into_iter().take(SHOWN).map(|(k, v)| {
                        div()
                            .flex()
                            .gap_1()
                            .max_w(px(300.))
                            .px_1p5()
                            .py(px(1.))
                            .rounded_sm()
                            .bg(theme::bg())
                            .border_1()
                            .border_color(theme::line())
                            .text_size(px(10.5))
                            .child(div().flex_shrink_0().text_color(theme::faint()).child(k))
                            .child(div().truncate().text_color(theme::muted()).child(v))
                    }))
                    .when(hidden > 0, |d| {
                        d.child(div().px_1().text_size(px(10.5)).text_color(theme::faint()).child(format!("+{hidden}")))
                    }),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .mt_auto()
                .pt_1()
                .child(icons::icon("file-text").size(px(11.)).text_color(theme::faint()))
                .child(
                    div()
                        .truncate()
                        .font_family(theme::mono_family())
                        .text_size(px(10.5))
                        .text_color(theme::faint())
                        .child(shown_path),
                ),
        )
}

impl Render for ClaudeConfigPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.filter.read(cx).value().trim().to_lowercase();
        let matching: Vec<&Item> = self
            .items
            .iter()
            .flatten()
            .filter(|item| {
                query.is_empty()
                    || item.name.to_lowercase().contains(&query)
                    || item.description.as_ref().is_some_and(|d| d.to_lowercase().contains(&query))
            })
            .collect();
        let mut counts: BTreeMap<Kind, usize> = BTreeMap::new();
        for item in &matching {
            *counts.entry(item.kind).or_default() += 1;
        }
        // A kind picked that the query no longer finds: show everything rather than nothing.
        let kind = self.kind.filter(|k| counts.contains_key(k));
        let mut groups: BTreeMap<Kind, Vec<Item>> = BTreeMap::new();
        for item in matching.iter().filter(|i| kind.is_none_or(|k| i.kind == k)) {
            groups.entry(item.kind).or_default().push((*item).clone());
        }
        let total = matching.len();
        // Two columns once the page has room for cards of ~500 px beside the sidebar.
        let columns = if window.viewport_size().width > px(1180.) { 2 } else { 1 };
        let home = store::paths::home_dir();

        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div().w(px(320.)).child(
                    Input::new(&self.filter)
                        .small()
                        .cleanable(true)
                        .prefix(icons::icon("search").size(px(13.)).text_color(theme::faint())),
                ),
            )
            .child(div().w(px(1.)).h(px(18.)).mx_1().bg(theme::line()))
            .child(filter_chip("kind-all", "Tout", total, kind.is_none()).on_click(cx.listener(|this, _, _, cx| {
                this.kind = None;
                cx.notify();
            })))
            .children(counts.iter().map(|(&k, &n)| {
                filter_chip(SharedString::from(format!("kind-{}", k.label())), k.label(), n, kind == Some(k)).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.kind = if this.kind == Some(k) { None } else { Some(k) };
                        cx.notify();
                    }),
                )
            }));

        let body = if self.items.is_none() {
            div().flex().justify_center().py_16().child(Spinner::new()).into_any_element()
        } else if self.items.as_ref().is_some_and(|i| i.is_empty()) {
            ui::widgets::empty_state(
                "sparkles",
                "Rien à charger",
                "Aucun skill, agent, command, rule ni CLAUDE.md pour ce projet.",
            )
            .into_any_element()
        } else if groups.is_empty() {
            ui::widgets::empty_state("search", "Aucun résultat", format!("Rien ne correspond à « {query} »."))
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap_6()
                .children(groups.into_iter().map(|(kind, items)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(ui::widgets::section_label(kind.label(), Some(items.len())))
                        .child(
                            div()
                                .grid()
                                .grid_cols(columns)
                                .gap_2p5()
                                .children(items.into_iter().map(|item| config_card(item, &home, cx))),
                        )
                }))
                .into_any_element()
        };

        div()
            .id("claude-config")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .child(
                div().px_8().pt_6().pb_4().border_b_1().border_color(theme::line()).child(
                    ui::widgets::page_column(PAGE_WIDTH)
                        .gap_4()
                        .child(ui::widgets::page_header(
                            "sparkles",
                            "Skills et agents",
                            "Ce que Claude Code charge pour ce projet : ses fichiers, ceux de ~/.claude et ceux de tes plugins. Clic pour ouvrir le fichier.",
                        ))
                        .child(toolbar),
                ),
            )
            .child(
                div()
                    .id("claude-config-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_8()
                    .py_5()
                    .child(ui::widgets::page_column(PAGE_WIDTH).child(body)),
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

    fn toggle_logs(&mut self, id: &str, cx: &mut Context<Self>) {
        self.logs = if self.logs.as_ref().is_some_and(|(open, _)| open == id) {
            None
        } else {
            Some((id.to_string(), "Chargement…".into()))
        };
        self.refresh(cx);
        cx.notify();
    }

    fn render_container(&self, c: &Container, first: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        use ui::widgets::{badge, icon_button};
        let running = c.state == "running";
        let color = match (c.state.as_str(), c.health.as_deref()) {
            ("running", Some("unhealthy")) => theme::danger(),
            ("running", Some("starting")) => theme::waiting(),
            ("running", _) => theme::done(),
            ("paused" | "restarting", _) => theme::waiting(),
            _ => theme::faint(),
        };
        let health = c.health.as_deref().and_then(|h| match h {
            "healthy" => Some(("sain", theme::done())),
            "unhealthy" => Some(("en échec", theme::danger())),
            "starting" => Some(("vérification…", theme::waiting())),
            _ => None,
        });
        let busy = self.busy.as_deref() == Some(c.id.as_str());
        let logs_open = self.logs.as_ref().is_some_and(|(id, _)| *id == c.id);
        let (id1, id2, id3, id4) = (c.id.clone(), c.id.clone(), c.id.clone(), c.id.clone());
        let name = c.name.clone();
        let code = docker::exit_code(&c.status).filter(|code| *code != 0);
        div()
            .id(SharedString::from(format!("container-{}", c.id)))
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_2p5()
            .when(!first, |d| d.border_t_1().border_color(theme::line()))
            .map(|d| if logs_open { d.bg(theme::accent().opacity(0.06)) } else { d.hover(|d| d.bg(theme::panel_2())) })
            // The state, as a dot with a halo.
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .size(px(18.))
                    .rounded_full()
                    .bg(color.opacity(0.15))
                    .child(div().size(px(8.)).rounded_full().bg(color)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if running { theme::fg() } else { theme::muted() })
                                    .child(c.compose_service.clone().unwrap_or_else(|| c.name.clone())),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(theme::mono_family())
                                    .text_size(px(11.))
                                    .text_color(theme::faint())
                                    .child(c.image.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            // Running goes without saying: the dot is green.
                            .when(!running, |d| d.child(badge(docker::state_label(&c.state), color)))
                            .when_some(health, |d, (label, color)| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(11.))
                                        .text_color(color)
                                        .child(icons::icon("heart-pulse").size(px(11.)).text_color(color))
                                        .child(label),
                                )
                            })
                            .child(div().text_size(px(11.)).text_color(theme::faint()).child(docker::since(&c.status)))
                            .when_some(code, |d, code| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(theme::danger_text())
                                        .child(format!("code {code}")),
                                )
                            })
                            .children(c.ports.iter().filter_map(|p| p.host.map(|host| (host, p.container))).map(
                                |(host, inner)| {
                                    div()
                                        .id(SharedString::from(format!("port-{}-{host}", c.id)))
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .border_1()
                                        .border_color(theme::working().opacity(0.3))
                                        .bg(theme::working().opacity(0.08))
                                        .font_family(theme::mono_family())
                                        .text_size(px(10.5))
                                        .text_color(theme::working())
                                        .hover(|d| d.bg(theme::working().opacity(0.18)))
                                        .tooltip(move |window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(format!(
                                                "Ouvrir http://localhost:{host} (port {inner} du conteneur)"
                                            ))
                                            .build(window, cx)
                                        })
                                        .child(format!(":{host}"))
                                        .child(icons::icon("arrow-up-right").size(px(10.)).text_color(theme::working()))
                                        .on_click(move |_, _, cx| cx.open_url(&format!("http://localhost:{host}")))
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_0p5()
                    .when(busy, |d| d.child(div().px_2().child(Spinner::new().xsmall())))
                    .when(!busy && running, |d| {
                        d.child(icon_button(format!("shell-{}", c.id), "terminal", "Ouvrir un shell").on_click(
                            cx.listener(move |_, _, _, cx| {
                                if let Some(command) = docker::shell_command(&name) {
                                    cx.emit(PageEvent::ContainerShell { command, title: name.clone() });
                                }
                            }),
                        ))
                        .child(
                            icon_button(format!("restart-{}", c.id), "rotate-ccw", "Redémarrer")
                                .on_click(cx.listener(move |this, _, _, cx| this.act(id1.clone(), "restart", cx))),
                        )
                        .child(
                            icon_button(format!("stop-{}", c.id), "square", "Arrêter")
                                .on_click(cx.listener(move |this, _, _, cx| this.act(id2.clone(), "stop", cx))),
                        )
                    })
                    .when(!busy && !running, |d| {
                        d.child(
                            icon_button(format!("start-{}", c.id), "play", "Démarrer")
                                .on_click(cx.listener(move |this, _, _, cx| this.act(id3.clone(), "start", cx))),
                        )
                    })
                    .child(
                        icon_button(
                            format!("logs-{}", c.id),
                            "scroll-text",
                            if logs_open { "Masquer les logs" } else { "Voir les logs" },
                        )
                        .when(logs_open, |d| d.bg(theme::accent().opacity(0.18)))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_logs(&id4, cx))),
                    ),
            )
    }
}

impl Render for DockerPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use ui::widgets::{empty_state, page_column, page_header, section_label};
        let list = match &self.result {
            Some(ListResult::Ok(list)) => Some(list.clone()),
            _ => None,
        };
        let body = match &self.result {
            None => div().flex().justify_center().py_16().child(Spinner::new()).into_any_element(),
            Some(ListResult::Missing) => empty_state(
                "container",
                "Docker n'est pas installé",
                "La commande docker est introuvable : installe Docker (ou Colima, OrbStack…) pour voir tes conteneurs ici.",
            )
            .into_any_element(),
            Some(ListResult::Daemon(message)) => empty_state(
                "container",
                "Docker ne répond pas",
                "Le moteur est peut-être arrêté : démarre Docker Desktop, Colima ou OrbStack.",
            )
            .child(
                div()
                    .mt_2()
                    .max_w(px(520.))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme::panel())
                    .font_family(theme::mono_family())
                    .text_size(px(11.))
                    .text_color(theme::faint())
                    .child(message.clone()),
            )
            .into_any_element(),
            Some(ListResult::Ok(list)) if list.is_empty() => {
                empty_state("container", "Aucun conteneur", "Aucun conteneur sur cette machine, ni lancé ni arrêté.")
                    .into_any_element()
            }
            Some(ListResult::Ok(list)) => {
                let (mine, others): (Vec<Container>, Vec<Container>) =
                    list.iter().cloned().partition(|c| c.belongs_to(&self.project_path));
                let has_mine = !mine.is_empty();
                let group = |title: &str, items: Vec<Container>, this: &Self, cx: &mut Context<Self>| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(section_label(title, Some(items.len())))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .rounded_lg()
                                .overflow_hidden()
                                .border_1()
                                .border_color(theme::line())
                                .bg(theme::panel())
                                .children(
                                    items
                                        .iter()
                                        .enumerate()
                                        .map(|(i, c)| this.render_container(c, i == 0, cx))
                                        .collect::<Vec<_>>(),
                                ),
                        )
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .when(!mine.is_empty(), |d| d.child(group("Ce projet", mine, self, cx)))
                    // The others by compose project, the containers started on their own last.
                    .children({
                        let mut by_project: BTreeMap<Option<String>, Vec<Container>> = BTreeMap::new();
                        for c in others {
                            by_project.entry(c.compose_project.clone()).or_default().push(c);
                        }
                        let alone = by_project.remove(&None);
                        let mut groups: Vec<(String, Vec<Container>)> =
                            by_project.into_iter().map(|(name, items)| (name.unwrap_or_default(), items)).collect();
                        if let Some(alone) = alone {
                            let title = if groups.is_empty() && !has_mine {
                                "Conteneurs de la machine"
                            } else {
                                "Sans compose"
                            };
                            groups.push((title.to_string(), alone));
                        }
                        groups.into_iter().map(|(title, items)| group(&title, items, self, cx)).collect::<Vec<_>>()
                    })
                    .into_any_element()
            }
        };

        // The header's summary: how many run, how many are stopped.
        let summary = list.filter(|l| !l.is_empty()).map(|list| {
            let running = list.iter().filter(|c| c.state == "running").count();
            let stopped = list.len() - running;
            let stat = |color: Hsla, value: usize, label: &'static str| {
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::line())
                    .bg(theme::panel())
                    .text_size(px(12.))
                    .child(div().size(px(7.)).rounded_full().bg(color))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(value.to_string()))
                    .child(div().text_color(theme::muted()).child(label))
            };
            div().flex().gap_2().child(stat(theme::done(), running, "en marche")).when(stopped > 0, |d| {
                d.child(stat(theme::faint(), stopped, if stopped > 1 { "arrêtés" } else { "arrêté" }))
            })
        });

        div()
            .id("docker")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .child(
                div().px_8().pt_6().pb_5().border_b_1().border_color(theme::line()).child(
                    page_column(PAGE_WIDTH).child(
                        page_header("container", "Docker", "Les conteneurs de la machine, ceux du projet en premier.")
                            .children(summary),
                    ),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div().id("docker-list").flex_1().min_w_0().overflow_y_scroll().px_8().py_5().child(
                            page_column(PAGE_WIDTH)
                                .gap_4()
                                .when_some(self.error.clone(), |d, e| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_start()
                                            .gap_2()
                                            .px_3()
                                            .py_2()
                                            .rounded_md()
                                            .border_1()
                                            .border_color(theme::danger().opacity(0.3))
                                            .bg(theme::danger().opacity(0.08))
                                            .text_size(px(12.))
                                            .text_color(theme::danger_text())
                                            .child(
                                                icons::icon("shield-alert")
                                                    .size(px(14.))
                                                    .text_color(theme::danger_text()),
                                            )
                                            .child(div().flex_1().child(e)),
                                    )
                                })
                                .child(body),
                        ),
                    )
                    .when_some(self.logs.clone(), |d, (id, text)| {
                        let name = match &self.result {
                            Some(ListResult::Ok(list)) => list
                                .iter()
                                .find(|c| c.id == id)
                                .map(|c| c.compose_service.clone().unwrap_or_else(|| c.name.clone())),
                            _ => None,
                        }
                        .unwrap_or_default();
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .w(relative(0.45))
                                .h_full()
                                .border_l_1()
                                .border_color(theme::line())
                                .bg(theme::panel())
                                .child(
                                    div()
                                        .flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_2()
                                        .h(px(40.))
                                        .px_3()
                                        .border_b_1()
                                        .border_color(theme::line())
                                        .child(icons::icon("scroll-text").size(px(14.)).text_color(theme::accent()))
                                        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child("Logs"))
                                        .child(
                                            div()
                                                .flex_1()
                                                .truncate()
                                                .font_family(theme::mono_family())
                                                .text_size(px(12.))
                                                .text_color(theme::muted())
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(theme::faint())
                                                .child("200 dernières lignes"),
                                        )
                                        .child(
                                            ui::widgets::icon_button("close-logs", "x", "Fermer les logs").on_click(
                                                cx.listener(|this, _, _, cx| {
                                                    this.logs = None;
                                                    cx.notify();
                                                }),
                                            ),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("docker-logs")
                                        .flex_1()
                                        .overflow_y_scroll()
                                        .px_3()
                                        .py_2()
                                        .bg(theme::bg())
                                        .font_family(theme::mono_family())
                                        .text_size(px(11.))
                                        .line_height(px(16.))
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
                                ),
                        )
                    }),
            )
    }
}
