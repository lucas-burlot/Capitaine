//! The Paramètres page, in two tabs: Général (the theme, the agent new agents start and where, the
//! editor, the keyboard shortcuts) and Comptes (each agent installed or not, and signed in or not).

use super::*;
use agents::accounts::{Account, Login};
use gpui_kit::component::kbd::Kbd;
use ui::widgets::{ButtonTone, badge, button, icon_tile, page_column, page_header, section_label};

/// The page's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SettingsTab {
    #[default]
    General,
    Accounts,
}

/// How wide the page reads.
const WIDTH: f32 = 920.;

/// A shortcut on the page: its label, the action, and the key context it's bound in. The keys
/// themselves are read from the keymap (`actions::bind`, and the crates' own `init`).
type Shortcut = (&'static str, Box<dyn Action>, Option<&'static str>);

/// The shortcuts listed on the page, by group.
fn shortcut_groups() -> Vec<(&'static str, Vec<Shortcut>)> {
    vec![
        (
            "Agents",
            vec![
                ("Nouvel agent Claude", Box::new(NewAgent), None),
                ("Basculer l'agent entre chat et terminal", Box::new(ToggleAgentView), None),
                ("Rechercher dans le chat", Box::new(chat::FindInChat), Some("Chat")),
            ],
        ),
        (
            "Onglets et panneaux",
            vec![
                ("Nouvel onglet", Box::new(NewTerminal), None),
                ("Fermer le panneau ou l'onglet", Box::new(ClosePane), None),
                ("Diviser à droite", Box::new(SplitRight), None),
                ("Diviser en bas", Box::new(SplitDown), None),
                ("Onglet suivant", Box::new(NextTab), None),
                ("Onglet précédent", Box::new(PrevTab), None),
                ("Panneau suivant", Box::new(NextPane), None),
                ("Panneau précédent", Box::new(PrevPane), None),
            ],
        ),
        (
            "Fenêtre",
            vec![
                ("Rechercher partout (fichiers, agents, actions)", Box::new(OpenPalette), None),
                ("Accueil", Box::new(GoHome), None),
                ("Revue Git", Box::new(OpenReview), None),
                ("Ajouter un projet", Box::new(AddProject), None),
                ("Retrouver un fichier", Box::new(FindFile), None),
                ("Barre latérale", Box::new(ToggleSidebar), None),
                ("Panneau de droite (fichiers, git)", Box::new(ToggleRightPanel), None),
                ("Paramètres", Box::new(OpenSettings), None),
                ("Quitter Capitaine", Box::new(Quit), None),
            ],
        ),
        (
            "Terminal et éditeur",
            vec![
                ("Copier la sélection", Box::new(Copy), Some("Terminal")),
                ("Coller", Box::new(Paste), Some("Terminal")),
                ("Aperçu (Markdown, CSV, SVG)", Box::new(TogglePreview), Some("FileEditor")),
                ("Aller à la définition (aussi Ctrl+clic)", Box::new(GoToDefinition), Some("FileEditor")),
                ("Problème suivant du fichier", Box::new(NextProblem), Some("FileEditor")),
            ],
        ),
    ]
}

/// The keys of `action`'s binding in `context`, one per key cap: `["Ctrl", "Shift", "N"]`, `["⌘", "N"]`.
fn keys_for(window: &Window, action: &dyn Action, context: Option<&str>) -> Vec<String> {
    let context = context.and_then(|c| KeyContext::parse(c).ok()).unwrap_or_default();
    let Some(binding) = window.highest_precedence_binding_for_action_in_context(action, context) else {
        return Vec::new();
    };
    let Some(stroke) = binding.keystrokes().first() else { return Vec::new() };
    let mac = cfg!(target_os = "macos");
    let m = stroke.modifiers();
    let mut keys: Vec<String> = [
        (m.control, if mac { "⌃" } else { "Ctrl" }),
        (m.alt, if mac { "⌥" } else { "Alt" }),
        (m.shift, if mac { "⇧" } else { "Shift" }),
        (m.platform, if mac { "⌘" } else { "Super" }),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, name)| name.to_string())
    .collect();
    keys.push(key_name(stroke.key()));
    keys
}

fn key_name(key: &str) -> String {
    match key {
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "enter" => "Entrée".into(),
        "escape" => "Échap".into(),
        "space" => "Espace".into(),
        "tab" => "Tab".into(),
        "backspace" => "⌫".into(),
        _ => {
            let mut chars = key.chars();
            chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
        }
    }
}

/// A part of the page: its icon, title and what it's for, then its content.
fn section(icon: &'static str, title: &'static str, description: &'static str) -> Div {
    div().flex().flex_col().gap_4().child(
        div().flex().items_center().gap_3().child(icon_tile(icon, theme::accent(), 30.)).child(
            div()
                .flex()
                .flex_col()
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_size(px(12.)).text_color(theme::muted()).child(description)),
        ),
    )
}

/// A theme's card: a small window drawn in its colors, its name, and a check when it's the one in use.
fn theme_card(palette: &'static theme::Palette, selected: bool) -> Stateful<Div> {
    let [bg, panel, line, fg, accent, red, green, yellow, blue] = palette.swatch();
    let bar = |width: f32, color: Hsla| div().flex_shrink_0().h(px(4.)).w(px(width)).rounded_full().bg(color);
    let dot = |color: Hsla| div().size(px(5.)).rounded_full().bg(color);
    let preview = div()
        .flex()
        .flex_col()
        .h(px(116.))
        .bg(bg)
        .border_b_1()
        .border_color(line)
        // The title bar.
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(3.))
                .h(px(14.))
                .px(px(6.))
                .bg(panel)
                .border_b_1()
                .border_color(line)
                .child(dot(red))
                .child(dot(yellow))
                .child(dot(green)),
        )
        .child(
            div()
                .flex()
                .flex_1()
                // The sidebar: a project selected, its agents.
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .w(px(54.))
                        .p(px(6.))
                        .bg(panel)
                        .border_r_1()
                        .border_color(line)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .p(px(3.))
                                .rounded(px(3.))
                                .bg(fg.opacity(0.07))
                                .child(div().size(px(6.)).rounded(px(1.5)).bg(accent))
                                .child(bar(24., fg.opacity(0.6))),
                        )
                        .child(div().flex().gap(px(3.)).pl(px(4.)).child(dot(green)).child(bar(22., fg.opacity(0.35))))
                        .child(div().flex().gap(px(3.)).pl(px(4.)).child(dot(blue)).child(bar(18., fg.opacity(0.35)))),
                )
                // A tab: a terminal with some output.
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .child(
                            div().flex().h(px(13.)).bg(panel).border_b_1().border_color(line).child(
                                div()
                                    .w(px(40.))
                                    .h_full()
                                    .bg(bg)
                                    .border_r_1()
                                    .border_color(line)
                                    .flex()
                                    .items_end()
                                    .child(div().h(px(1.5)).w_full().bg(accent)),
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.))
                                .p(px(7.))
                                .child(div().flex().gap_1().child(bar(8., green)).child(bar(44., fg.opacity(0.8))))
                                .child(bar(70., fg.opacity(0.45)))
                                .child(div().flex().gap_1().child(bar(20., blue)).child(bar(28., yellow)))
                                .child(bar(52., red.opacity(0.9)))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(bar(8., green))
                                        .child(div().w(px(5.)).h(px(8.)).bg(accent)),
                                ),
                        ),
                ),
        );
    div()
        .id(SharedString::from(format!("theme-{}", palette.id)))
        .relative()
        .flex()
        .flex_col()
        .rounded_lg()
        .overflow_hidden()
        .cursor_pointer()
        .border_1()
        .map(|d| {
            if selected {
                d.border_color(theme::accent())
            } else {
                d.border_color(theme::line()).hover(|d| d.border_color(theme::faint()))
            }
        })
        .child(preview)
        .child(
            div()
                .flex()
                .flex_col()
                .px_3()
                .py_2()
                .bg(theme::panel())
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(palette.name))
                .child(div().text_size(px(11.)).text_color(theme::muted()).child(palette.description)),
        )
        .when(selected, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(20.))
                    .right(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(18.))
                    .rounded_full()
                    .bg(theme::accent())
                    .child(icons::icon("check").size(px(11.)).text_color(theme::bg())),
            )
        })
}

/// One of the two ways a new agent opens: an icon, what it is, and a radio.
fn agent_option(
    id: &'static str,
    icon: &'static str,
    title: &'static str,
    description: &'static str,
    on: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_1()
        .min_w_0()
        .items_start()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .cursor_pointer()
        .map(|d| {
            if on {
                d.border_color(theme::accent()).bg(theme::accent().opacity(0.06))
            } else {
                d.border_color(theme::line()).hover(|d| d.border_color(theme::faint()).bg(theme::panel()))
            }
        })
        .child(icon_tile(icon, if on { theme::accent() } else { theme::muted() }, 32.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(title))
                .child(div().text_size(px(12.)).text_color(theme::muted()).child(description)),
        )
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .size(px(16.))
                .rounded_full()
                .border_1()
                .border_color(if on { theme::accent() } else { theme::faint() })
                .when(on, |d| d.child(div().size(px(8.)).rounded_full().bg(theme::accent()))),
        )
}

impl Workspace {
    pub(super) fn render_settings(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let current = theme::current().id;
        let chat = AgentSettings::load().chat;
        let wide = window.viewport_size().width > px(1280.);

        let themes = section("palette", "Thème", "Appliqué à toute la fenêtre, terminaux et éditeur compris.").child(
            div().grid().grid_cols(if wide { 4 } else { 2 }).gap_3().children(theme::THEMES.iter().map(|palette| {
                theme_card(palette, palette.id == current).on_click(cx.listener(move |_, _, _, cx| {
                    theme::set(palette.id, cx);
                    UiState::update(|s| s.theme = palette.id.to_string());
                    cx.notify();
                }))
            })),
        );

        let picked = AgentSettings::load().agent;
        let new_agent = keys_for(window, &NewAgent, None).join(if cfg!(target_os = "macos") { "" } else { "+" });
        let agents = section(
            "bot",
            "Nouvel agent",
            if new_agent.is_empty() {
                "L'agent qui part quand tu crées un agent, et où il s'ouvre."
            } else {
                "L'agent qui part quand tu crées un agent (bouton Agent ou son raccourci), et où il s'ouvre."
            },
        )
        .child(div().flex().gap_3().children(AgentKind::ALL.into_iter().map(|kind| {
            agent_pick(kind, kind == picked).on_click(cx.listener(move |_, _, _, cx| {
                AgentSettings::update(|s| s.agent = kind);
                cx.notify();
            }))
        })))
        .child(
            div()
                .flex()
                .gap_3()
                .child(
                    agent_option(
                        "agent-in-terminal",
                        "terminal",
                        "Dans un terminal",
                        "L'interface de l'agent telle quelle, avec toutes ses commandes.",
                        !chat,
                    )
                    .on_click(cx.listener(|_, _, _, cx| {
                        AgentSettings::update(|s| s.chat = false);
                        cx.notify();
                    })),
                )
                .child(
                    agent_option(
                        "agent-in-chat",
                        "message-square",
                        "En chat",
                        "Réponses en Markdown, outils repliés, permissions et questions en cartes.",
                        chat,
                    )
                    .on_click(cx.listener(|_, _, _, cx| {
                        AgentSettings::update(|s| s.chat = true);
                        cx.notify();
                    })),
                ),
        );

        let auto_install = UiState::load().lsp_auto_install;
        let editor = section(
            "file-pen",
            "Éditeur",
            "Les serveurs de langue (LSP) soulignent les erreurs, décrivent un symbole au survol et trouvent sa définition.",
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_4()
                .p_4()
                .rounded_lg()
                .border_1()
                .border_color(theme::line())
                .bg(theme::panel())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .child("Installer les serveurs de langue automatiquement"),
                        )
                        .child(div().text_size(px(12.)).text_color(theme::muted()).child(format!(
                            "Quand ta machine n'a pas celui d'un fichier ouvert, Capitaine le télécharge dans {} \
                             (rust-analyzer, typescript-language-server, pyright…). Celui de ta machine passe toujours en premier.",
                            store::paths::tildify(&lsp::install::root().to_string_lossy())
                        ))),
                )
                .child(
                    gpui_kit::component::switch::Switch::new("lsp-auto-install").checked(auto_install).on_click(
                        cx.listener(|_, on: &bool, _, cx| {
                            let on = *on;
                            UiState::update(|s| s.lsp_auto_install = on);
                            cx.notify();
                        }),
                    ),
                ),
        );

        let shortcuts = section(
            "keyboard",
            "Raccourcis clavier",
            if cfg!(target_os = "macos") {
                "Les raccourcis de la fenêtre."
            } else {
                "Ctrl + lettre reste au shell (Ctrl C, Ctrl R…), d'où les raccourcis en Ctrl Shift."
            },
        )
        .child(div().grid().grid_cols(if wide { 2 } else { 1 }).gap_x_4().gap_y_5().children(
            shortcut_groups().into_iter().map(|(group, items)| {
                div().flex().flex_col().gap_2().child(section_label(group, None)).child(
                    div()
                        .flex()
                        .flex_col()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme::line())
                        .bg(theme::panel())
                        .children(items.into_iter().enumerate().map(|(i, (label, action, context))| {
                            let keys = keys_for(window, action.as_ref(), context);
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .px_3()
                                .py(px(7.))
                                .when(i > 0, |d| d.border_t_1().border_color(theme::line()))
                                .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).child(label))
                                .child(div().flex().gap_1().children(keys.into_iter().map(|k| Kbd::label(k).outline())))
                        })),
                )
            }),
        ));

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .pt_4()
            .border_t_1()
            .border_color(theme::line())
            .text_size(px(11.))
            .text_color(theme::faint())
            .child(icons::logo().size(px(14.)))
            .child(format!("Capitaine {}", crate::updater::current_version()))
            .child("·")
            .child(
                div()
                    .id("release-notes")
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .cursor_pointer()
                    .hover(|d| d.text_color(theme::accent()))
                    .child("Notes de version")
                    .child(icons::icon("arrow-up-right").size(px(11.)).text_color(theme::faint()))
                    .on_click(|_, _, cx| cx.open_url(crate::updater::RELEASES_PAGE)),
            );

        let tab = self.settings_tab;
        let tabs = div().flex().gap_5().children(
            [(SettingsTab::General, "Général"), (SettingsTab::Accounts, "Comptes")].map(|(value, label)| {
                let on = tab == value;
                div()
                    .id(SharedString::from(format!("settings-tab-{label}")))
                    .pb(px(9.))
                    .border_b_2()
                    .border_color(if on { theme::accent() } else { transparent_black() })
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if on { theme::fg() } else { theme::muted() })
                    .cursor_pointer()
                    .hover(|d| d.text_color(theme::fg()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.show_settings_tab(value, cx)))
            }),
        );
        let body = match tab {
            SettingsTab::General => {
                page_column(WIDTH).gap_8().child(themes).child(agents).child(editor).child(shortcuts).child(footer)
            }
            SettingsTab::Accounts => page_column(WIDTH).gap_6().child(self.render_accounts(cx)),
        };

        div()
            .id("settings")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .child(
                div().px_8().pt_6().border_b_1().border_color(theme::line()).child(
                    page_column(WIDTH)
                        .gap_5()
                        .child(page_header(
                            "settings",
                            "Paramètres",
                            "Le thème, les agents et leurs comptes, l'éditeur et les raccourcis clavier.",
                        ))
                        .child(tabs),
                ),
            )
            .child(div().id("settings-body").flex_1().overflow_y_scroll().px_8().py_6().child(body))
            .into_any_element()
    }
}

/// One of the agents to pick for new agents: its mark, its name, and a radio.
fn agent_pick(kind: AgentKind, on: bool) -> Stateful<Div> {
    let app = if kind.is_claude() { "claude-code".to_string() } else { kind.label().to_lowercase() };
    div()
        .id(SharedString::from(format!("agent-pick-{}", kind.label())))
        .flex()
        .flex_1()
        .items_center()
        .gap_3()
        .px_4()
        .py_3()
        .rounded_lg()
        .border_1()
        .cursor_pointer()
        .map(|d| {
            if on {
                d.border_color(theme::accent()).bg(theme::accent().opacity(0.06))
            } else {
                d.border_color(theme::line()).hover(|d| d.border_color(theme::faint()).bg(theme::panel()))
            }
        })
        .children(icons::agent_logo(&app).map(|logo| logo.size(px(18.))))
        .child(div().flex_1().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(kind.label()))
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .size(px(16.))
                .rounded_full()
                .border_1()
                .border_color(if on { theme::accent() } else { theme::faint() })
                .when(on, |d| d.child(div().size(px(8.)).rounded_full().bg(theme::accent()))),
        )
}

impl Workspace {
    /// Shows a tab of the page; Comptes reads the accounts again each time.
    pub(super) fn show_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.settings_tab = tab;
        if tab == SettingsTab::Accounts {
            self.refresh_accounts(cx);
        }
        cx.notify();
    }

    /// Reads which agents are installed and signed in, away from the interface.
    pub(super) fn refresh_accounts(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            let accounts = cx.background_executor().spawn(async move { agents::accounts::read_all() }).await;
            let _ = this.update(cx, |this, cx| {
                this.accounts = Some(accounts);
                cx.notify();
            });
        });
        self._tasks.push(task);
    }

    /// Runs `command` in a new terminal of the active project (to install an agent, or sign in).
    fn run_in_terminal(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.active_project.clone() {
            self.new_tab(&project, PaneStart::Shell(Some(command.to_string())), window, cx);
        }
    }

    fn render_accounts(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(accounts) = self.accounts.clone() else {
            return div()
                .text_size(px(13.))
                .text_color(theme::muted())
                .child("Lecture des comptes…")
                .into_any_element();
        };
        let has_project = self.active_project.is_some();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(theme::muted()).child(
                        "Lu dans les fichiers de chaque agent, sur cette machine : rien n'est envoyé. Une connexion se fait \
                         dans un terminal, avec la commande de l'agent.",
                    ))
                    .child(
                        button("accounts-refresh", "Actualiser", ButtonTone::Secondary)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_accounts(cx))),
                    ),
            )
            .children(accounts.into_iter().map(|account| self.render_account(account, has_project, cx)))
            .into_any_element()
    }

    fn render_account(&self, account: Account, has_project: bool, cx: &mut Context<Self>) -> AnyElement {
        let kind = account.kind;
        let app = if kind.is_claude() { "claude-code".to_string() } else { kind.label().to_lowercase() };
        let installed = account.program.is_some();
        let adapter_missing = account.adapter.as_ref().is_some_and(|(_, path)| path.is_none());
        let (status, color) = match (&account.login, installed) {
            (_, false) => ("Non installé", theme::faint()),
            (Login::SignedOut, true) => ("Non connecté", theme::waiting()),
            (_, true) if adapter_missing => ("Chat indisponible", theme::waiting()),
            (_, true) => ("Connecté", theme::done()),
        };
        let who = match &account.login {
            Login::Account { email, detail } => {
                let parts: Vec<String> = email.iter().chain(detail.iter()).cloned().collect();
                if parts.is_empty() { "Compte connecté".to_string() } else { parts.join(" · ") }
            }
            Login::ApiKey(source) => format!("Clé API ({source})"),
            Login::SignedOut => "Aucun compte connecté".to_string(),
        };
        let line = |label: &str, value: String| {
            div()
                .flex()
                .gap_2()
                .text_size(px(12.5))
                .child(div().w(px(110.)).flex_shrink_0().text_color(theme::muted()).child(label.to_string()))
                .child(div().min_w_0().truncate().font_family(theme::mono_family()).text_size(px(12.)).child(value))
        };
        let path = |p: &Option<std::path::PathBuf>| {
            p.as_ref().map(|p| store::paths::tildify(&p.to_string_lossy())).unwrap_or_else(|| "introuvable".into())
        };
        // What to do next, run in a terminal of the active project.
        let action = if !installed || adapter_missing {
            Some(("Installer dans un terminal", account.install))
        } else if account.login == Login::SignedOut {
            Some(("Se connecter dans un terminal", account.login_command))
        } else {
            None
        };
        div()
            .id(SharedString::from(format!("account-{}", kind.label())))
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(theme::line())
            .bg(theme::panel())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .size(px(34.))
                            .rounded(px(9.))
                            .bg(theme::raised())
                            .children(icons::agent_logo(&app).map(|logo| logo.size(px(18.)))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(kind.label()))
                            .child(div().truncate().text_size(px(12.5)).text_color(theme::muted()).child(who)),
                    )
                    .child(badge(status, color)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(line("Commande", path(&account.program)))
                    .when_some(account.adapter.clone(), |d, (name, adapter)| {
                        d.child(line("Adaptateur chat", format!("{name} : {}", path(&adapter))))
                    }),
            )
            .when_some(action, |d, (label, command)| {
                let command = command.to_string();
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::mono_family())
                                .text_size(px(12.))
                                .text_color(theme::muted())
                                .child(command.clone()),
                        )
                        .child(
                            button(
                                SharedString::from(format!("account-action-{}", kind.label())),
                                label,
                                ButtonTone::Primary,
                            )
                            .when(!has_project, |d| d.opacity(0.5))
                            .on_click(
                                cx.listener(move |this, _, window, cx| this.run_in_terminal(&command, window, cx)),
                            ),
                        ),
                )
            })
            .into_any_element()
    }
}
