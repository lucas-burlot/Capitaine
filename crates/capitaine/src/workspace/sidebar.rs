//! The sidebar: Accueil and Tâches planifiées, then the projects with their branch and agents.

use super::*;

impl Workspace {
    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let projects: Vec<Project> = self.projects.list().to_vec();
        let waiting =
            self.panes.values().filter(|p| p.agent.as_ref().is_some_and(|a| a.state == AgentState::Blocked)).count();
        let home = self.page == Some(Page::Home);
        let schedules = self.page == Some(Page::Schedules);
        let active_schedules = self.schedules.list().iter().filter(|t| t.enabled).count();

        div()
            .id("sidebar")
            .relative()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .h_full()
            .w(self.sidebar_width)
            .bg(theme::panel())
            .border_r_1()
            .border_color(theme::line())
            .child(
                div()
                    .id("project-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap(px(6.))
                    .px(px(12.))
                    .py(px(14.))
                    .child(
                        div()
                            .id("nav-home")
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .h(px(34.))
                            .px(px(10.))
                            .rounded(px(9.))
                            .cursor_pointer()
                            .font_weight(FontWeight::MEDIUM)
                            .when(home, |d| d.bg(theme::raised()))
                            .hover(|d| d.bg(theme::panel_2()))
                            .on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx)))
                            .child(icons::icon("inbox").size(px(16.)).text_color(if home {
                                theme::accent()
                            } else {
                                theme::fg()
                            }))
                            .child(div().flex_1().child("Accueil"))
                            .when(waiting > 0, |d| d.child(count_badge(waiting, theme::waiting()))),
                    )
                    .child(
                        div()
                            .id("nav-schedules")
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .h(px(34.))
                            .px(px(10.))
                            .rounded(px(9.))
                            .cursor_pointer()
                            .font_weight(FontWeight::MEDIUM)
                            .when(schedules, |d| d.bg(theme::raised()))
                            .hover(|d| d.bg(theme::panel_2()))
                            .on_click(cx.listener(|this, _, window, cx| this.open_schedules(window, cx)))
                            .child(icons::icon("alarm-clock").size(px(16.)).text_color(if schedules {
                                theme::accent()
                            } else {
                                theme::fg()
                            }))
                            .child(div().flex_1().child("Tâches planifiées"))
                            .when(active_schedules > 0, |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme::muted())
                                        .child(active_schedules.to_string()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .pt(px(14.))
                            .pb(px(2.))
                            .px_1()
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::muted())
                                    .child("PROJETS"),
                            )
                            .child(icon_button("add-project", "plus", "Ajouter un projet").on_click(
                                cx.listener(|this, _, window, cx| this.add_project(&AddProject, window, cx)),
                            )),
                    )
                    .children(projects.iter().map(|project| self.render_project(project, cx)))
                    .when(projects.is_empty(), |this| {
                        this.child(
                            div()
                                .px_2()
                                .py_3()
                                .text_size(px(12.5))
                                .text_color(theme::muted())
                                .child("Aucun projet. Ajoute un dossier pour commencer."),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .px(px(12.))
                    .pt(px(10.))
                    .pb(px(12.))
                    .border_t_1()
                    .border_color(theme::line())
                    .child(self.usage.clone())
                    .child(self.update_card.clone()),
            )
            // Drag handle on the right edge.
            .child(
                div()
                    .id("sidebar-resize")
                    .absolute()
                    .top_0()
                    .right(px(-3.))
                    .w(px(6.))
                    .h_full()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.resizing_sidebar = true;
                            cx.stop_propagation();
                        }),
                    ),
            )
    }

    pub(super) fn toggle_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Some(page) {
            self.page = None;
            self.focus_active_pane(window, cx);
        } else {
            self.page = Some(page);
            if page == Page::ClaudeConfig
                && let Some(project) = self.active_project.clone()
                && let Some((p, _)) = self.config_pages.get(&project)
            {
                // Read again each time it's shown.
                p.update(cx, |p, cx| p.reload(cx));
            }
            // The accounts too: an agent may have been installed or signed in since.
            if page == Page::Settings && self.settings_tab == settings::SettingsTab::Accounts {
                self.refresh_accounts(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn on_page_event(&mut self, event: &PageEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.active_project.clone() else { return };
        match event {
            PageEvent::OpenFile(path) => self.open_file(&project, path.clone(), window, cx),
            PageEvent::ContainerShell { command, title } => {
                self.new_tab(&project, PaneStart::Shell(Some(command.clone())), window, cx);
                if let Some(tab) = self.current_tab().map(|t| t.id.clone())
                    && let Some(tab) = self.tabs.get_mut(&tab)
                {
                    tab.custom_title = Some(title.clone());
                }
            }
        }
    }

    /// The page covering the tabs, made the first time it's shown.
    pub(super) fn render_page(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // Paramètres and the scheduled tasks are the app's; the other pages are the active project's.
        match page {
            Page::Settings => return Some(self.render_settings(window, cx)),
            Page::Home => return Some(self.render_home(window, cx)),
            Page::Schedules => return Some(self.render_schedules(window, cx)),
            Page::Review => return self.render_review(window, cx),
            Page::ClaudeConfig | Page::Docker => {}
        }
        let project = self.active_project().cloned()?;
        Some(if page == Page::ClaudeConfig {
            if !self.config_pages.contains_key(&project.id) {
                let view = cx.new(|cx| ClaudeConfigPage::new(project.path.clone(), window, cx));
                let sub = cx.subscribe_in(&view, window, |this, _, event: &PageEvent, window, cx| {
                    this.on_page_event(event, window, cx)
                });
                self.config_pages.insert(project.id.clone(), (view, sub));
            }
            self.config_pages[&project.id].0.clone().into_any_element()
        } else {
            if self.docker_page.is_none() {
                let view = cx.new(|cx| DockerPage::new(project.path.clone(), cx));
                let sub = cx.subscribe_in(&view, window, |this, _, event: &PageEvent, window, cx| {
                    this.on_page_event(event, window, cx)
                });
                self.docker_page = Some((view, sub));
            }
            let view = self.docker_page.as_ref().unwrap().0.clone();
            view.update(cx, |v, cx| v.set_project(project.path.clone(), cx));
            view.into_any_element()
        })
    }

    pub(super) fn render_project(&self, project: &Project, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = self.active_project.as_deref() == Some(project.id.as_str());
        let pane_ids = self.pane_order.get(&project.id).cloned().unwrap_or_default();
        let panes: Vec<&Pane> = pane_ids.iter().filter_map(|id| self.panes.get(id)).collect();
        let unread = panes.iter().any(|p| p.unread);
        let agents: Vec<&Pane> = panes.iter().copied().filter(|p| p.agent.is_some()).collect();
        let shells = panes.len() - agents.len();
        let id = project.id.clone();
        let initial: String = project.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let branch = self.branches.get(&project.id).cloned();
        // A project without agents says why it's worth a look: someone waits, or the shells.
        let note = if agents.is_empty() && shells > 0 {
            Some((format!("{shells} terminal{}", if shells > 1 { "aux" } else { "" }), theme::muted()))
        } else {
            None
        };

        let row = div()
            .id(SharedString::from(format!("project-{}", project.id)))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(6.))
            .py(px(4.))
            .rounded(px(10.))
            .cursor_pointer()
            .hover(|this| this.bg(theme::panel_2()))
            .tooltip({
                let path = project.path.clone();
                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(window, cx)
            })
            // Dragged onto another project: takes its place.
            .on_drag(DraggedProject { id: project.id.clone(), name: project.name.clone() }, |drag, _, _, cx| {
                cx.new(|_| drag.clone())
            })
            .drag_over::<DraggedProject>(|style, _, _, _| style.bg(theme::accent().opacity(0.12)))
            .on_drop(cx.listener({
                let id = id.clone();
                move |this, dragged: &DraggedProject, _, cx| this.drop_project(&dragged.id, &id, cx)
            }))
            .on_click(cx.listener({
                let id = id.clone();
                let name = project.name.clone();
                move |this, event, window, cx| {
                    this.select_project(&id, window, cx);
                    if is_double_click(event) {
                        this.start_rename(RenameTarget::Project(id.clone()), name.clone(), window, cx);
                    }
                }
            }))
            .child(
                div()
                    .flex()
                    .size(px(26.))
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(if active { theme::tint(theme::accent(), 0.16) } else { theme::raised() })
                    .text_color(if active { theme::accent() } else { theme::muted() })
                    .child(initial),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(match self.rename_field(&RenameTarget::Project(project.id.clone()), cx) {
                        Some(field) => field,
                        None => div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if active { theme::fg() } else { theme::muted() })
                            .child(project.name.clone())
                            .into_any_element(),
                    })
                    .when_some(branch, |this, info| {
                        let id = id.clone();
                        this.child(
                            div()
                                .id(SharedString::from(format!("branch-line-{id}")))
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new("Ouvrir le panneau Git")
                                        .build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.select_project(&id, window, cx);
                                    this.right_open = true;
                                    this.right_view = RightView::Git;
                                    this.schedule_save(cx);
                                    cx.notify();
                                }))
                                .child(render_branch(&info)),
                        )
                    }),
            )
            .when_some(note, |this, (text, color)| {
                this.child(div().flex_shrink_0().text_size(px(12.)).text_color(color).child(text))
            })
            .when(unread, |this| this.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(theme::accent())))
            .context_menu({
                let id = id.clone();
                let name = project.name.clone();
                let path = project.path.clone();
                let entity = cx.entity();
                move |menu, _, _| {
                    let (up, down, reveal, remove) = (id.clone(), id.clone(), path.clone(), id.clone());
                    let (e1, e2, e3, e4) = (entity.clone(), entity.clone(), entity.clone(), entity.clone());
                    let (rename, name) = (id.clone(), name.clone());
                    menu.item(PopupMenuItem::new("Renommer").on_click(move |_, window, cx| {
                        e4.update(cx, |this, cx| {
                            this.start_rename(RenameTarget::Project(rename.clone()), name.clone(), window, cx)
                        })
                    }))
                    .item(
                        PopupMenuItem::new("Monter")
                            .on_click(move |_, _, cx| e1.update(cx, |this, cx| this.move_project(&up, -1, cx))),
                    )
                    .item(
                        PopupMenuItem::new("Descendre")
                            .on_click(move |_, _, cx| e2.update(cx, |this, cx| this.move_project(&down, 1, cx))),
                    )
                    .item(
                        PopupMenuItem::new(if cfg!(target_os = "macos") {
                            "Afficher dans le Finder"
                        } else {
                            "Ouvrir l'emplacement"
                        })
                        .on_click(move |_, _, cx| cx.reveal_path(std::path::Path::new(&reveal))),
                    )
                    .separator()
                    .item(PopupMenuItem::new("Retirer de la liste").on_click(
                        move |_, window, cx| e3.update(cx, |this, cx| this.remove_project(&remove, window, cx)),
                    ))
                }
            });

        div().flex().flex_col().child(row).when(!agents.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .ml(px(18.))
                    .pl(px(8.))
                    .mt(px(2.))
                    .border_l_1()
                    .border_color(theme::line())
                    .children(agents.into_iter().filter_map(|pane| {
                        let agent = pane.agent.as_ref()?;
                        Some(self.render_agent(pane, agent, cx))
                    })),
            )
        })
    }

    /// Whether `pane` is the one in front: the active pane of the shown tab, no page over it.
    pub(super) fn is_front_pane(&self, pane: &Pane) -> bool {
        self.page.is_none()
            && self.active_project.as_deref() == Some(pane.project_id.as_str())
            && self.current_tab().is_some_and(|t| t.id == pane.tab_id && t.active_pane == pane.id)
    }

    /// An agent under its project: its state, the question it waits on, its subagents.
    pub(super) fn render_agent(
        &self,
        pane: &Pane,
        agent: &AgentSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let pane_id = pane.id.clone();
        let title = pane.label();
        let entity = cx.entity();
        let front = self.is_front_pane(pane);
        let elapsed = agent.since.elapsed().as_secs();
        let state = agent.state_text();
        let state_line = if agent.state == AgentState::Working && elapsed >= 5 {
            format!("{state} · {}", format_duration(elapsed))
        } else {
            state.to_string()
        };
        let message = agent
            .msg
            .as_deref()
            .filter(|_| agent.state == AgentState::Blocked)
            .map(agent_status::message_text)
            .map(String::from);
        let tone = state_color(agent.state);
        // A chat working in an isolated copy of the project.
        let isolated = match &pane.view {
            PaneView::Chat(chat) => Some(chat.read(cx).cwd.clone()),
            PaneView::Terminal(_) => None,
        }
        .filter(|cwd| crate::worktrees::is_worktree_of(cwd, &pane.project_id));
        let branch = isolated.as_deref().and_then(crate::worktrees::branch_of);

        div()
            .id(SharedString::from(format!("agent-{pane_id}")))
            .flex()
            .gap(px(10.))
            .items_start()
            .px(px(10.))
            .py(px(7.))
            .rounded(px(10.))
            .cursor_pointer()
            .when(front, |d| d.bg(theme::raised()).border_1().border_color(theme::line_strong()))
            .when(!front, |d| d.border_1().border_color(transparent_black()))
            .hover(|this| this.bg(theme::panel_2()))
            .on_click(cx.listener({
                let (pane_id, title) = (pane_id.clone(), title.clone());
                move |this, event, window, cx| {
                    // Double-click: rename it, as a project or a tab.
                    if is_double_click(event) {
                        this.start_rename(RenameTarget::Agent(pane_id.clone()), title.clone(), window, cx);
                    } else {
                        this.focus_pane(&pane_id, window, cx);
                    }
                }
            }))
            .context_menu({
                let (pane_id, title) = (pane_id.clone(), title.clone());
                let isolated = isolated.clone();
                move |menu, _, _| {
                    let (e1, e2, e3, id1, id2, id3, title) = (
                        entity.clone(),
                        entity.clone(),
                        entity.clone(),
                        pane_id.clone(),
                        pane_id.clone(),
                        pane_id.clone(),
                        title.clone(),
                    );
                    let menu = menu
                        .item(PopupMenuItem::new("Renommer").on_click(move |_, window, cx| {
                            e1.update(cx, |this, cx| {
                                this.start_rename(RenameTarget::Agent(id1.clone()), title.clone(), window, cx)
                            })
                        }))
                        .item(PopupMenuItem::new("Aller à l’agent").on_click(move |_, window, cx| {
                            e2.update(cx, |this, cx| this.focus_pane(&id2, window, cx))
                        }));
                    match isolated.clone() {
                        Some(dir) => menu.separator().item(
                            PopupMenuItem::new("Fermer et supprimer la copie isolée").on_click(move |_, window, cx| {
                                e3.update(cx, |this, cx| this.remove_isolated_copy(&id3, &dir, window, cx))
                            }),
                        ),
                        None => menu,
                    }
                }
            })
            .child(div().mt(px(4.)).child(status_glyph(&format!("agent-glyph-{pane_id}"), agent.state, agent.kind)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(match self.rename_field(&RenameTarget::Agent(pane_id.clone()), cx) {
                        Some(field) => field,
                        // The agent's mark before its name: Claude, Gemini or Codex at a glance.
                        None => div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .children(icons::agent_logo(&agent.app).map(|logo| logo.size(px(13.))))
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(title))
                            .into_any_element(),
                    })
                    .child(div().text_size(px(12.5)).text_color(tone).child(state_line))
                    .when_some(branch, |this, branch| {
                        this.child(
                            div()
                                .truncate()
                                .font_family(theme::mono_family())
                                .text_size(px(11.))
                                .text_color(theme::muted())
                                .child(format!("copie isolée · {branch}")),
                        )
                    })
                    .when_some(message, |this, msg| {
                        this.child(div().text_size(px(12.)).text_color(theme::muted()).line_clamp(2).child(msg))
                    })
                    .children(agent.children.iter().map(|child| {
                        let depth = child.id.matches('/').count();
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .pl(px(10. * depth as f32))
                            .text_size(px(12.))
                            .text_color(theme::muted())
                            .child(status_dot(child.state, child.kind))
                            .child(div().truncate().child(child.title.clone().unwrap_or_else(|| "Sous-agent".into())))
                    })),
            )
    }
}

impl Workspace {
    /// Closes the agent, then removes its isolated copy (git refuses while it holds changes not
    /// committed: the copy then stays, and says why). Its branch stays.
    pub(super) fn remove_isolated_copy(
        &mut self,
        pane_id: &str,
        dir: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.panes.get(pane_id).and_then(|p| self.projects.get(&p.project_id)).cloned() else {
            return;
        };
        self.close_pane(pane_id, window, cx);
        let dir = dir.to_string();
        cx.spawn_in(window, async move |_, cx| {
            let removed =
                cx.background_executor().spawn(async move { crate::worktrees::remove(&project.path, &dir) }).await;
            if let Err(error) = removed {
                let _ = cx.update(|window, cx| {
                    use gpui_kit::component::WindowExt as _;
                    window.push_notification(format!("Copie isolée gardée : {error}"), cx);
                });
            }
        })
        .detach();
    }
}

/// A count in a tinted pill: the agents waiting on you, in the sidebar and on the home screen.
pub(super) fn count_badge(count: usize, color: Hsla) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px(px(7.))
        .rounded_full()
        .bg(theme::tint(color, 0.16))
        .font_family(theme::mono_family())
        .text_size(px(11.))
        .text_color(color)
        .child(count.to_string())
}

/// An agent's state as a glyph: a pulsing dot when it waits on you, a spinning ring while it works,
/// a full dot when it's done, an empty ring at rest.
pub(super) fn status_glyph(id: &str, state: AgentState, kind: Option<BlockKind>) -> AnyElement {
    let label = agent_status::state_label(state, kind);
    let id = SharedString::from(format!("{id}-{label}"));
    match state {
        AgentState::Working => div()
            .id(id)
            .flex_shrink_0()
            .size(px(11.))
            .rounded_full()
            .border_2()
            .border_color(theme::tint(theme::working(), 0.35))
            .child(div().absolute().top(px(-2.)).left(px(-2.)).size(px(11.)).child(
                svg().path("icons/loader-circle.svg").size(px(11.)).text_color(theme::working()).with_animation(
                    "spin",
                    Animation::new(Duration::from_millis(900)).repeat(),
                    |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
                ),
            ))
            .relative()
            .into_any_element(),
        AgentState::Blocked => div()
            .id(id)
            .flex_shrink_0()
            .size(px(10.))
            .rounded_full()
            .bg(theme::waiting())
            .with_animation(
                "pulse",
                Animation::new(Duration::from_millis(1800)).repeat().with_easing(pulsating_between(0.45, 1.)),
                |d, delta| d.opacity(delta),
            )
            .into_any_element(),
        _ => status_dot(state, kind).size(px(10.)).into_any_element(),
    }
}

pub(super) fn format_duration(secs: u64) -> String {
    if secs < 60 { format!("{secs} s") } else { format!("{} min", secs / 60) }
}

pub(super) fn state_color(state: AgentState) -> Hsla {
    match state {
        AgentState::Working => theme::working(),
        AgentState::Blocked => theme::waiting(),
        AgentState::Done => theme::done(),
        AgentState::Error => theme::danger(),
        AgentState::Idle => theme::faint(),
    }
}

pub(super) fn status_dot(state: AgentState, kind: Option<BlockKind>) -> Stateful<Div> {
    let label = agent_status::state_label(state, kind);
    div()
        .size(px(8.))
        .flex_shrink_0()
        .rounded_full()
        .bg(state_color(state))
        .when(state == AgentState::Idle, |d| d.bg(transparent_black()).border(px(1.5)).border_color(theme::muted()))
        .id(SharedString::from(label))
}

pub(super) fn render_branch(info: &BranchInfo) -> impl IntoElement {
    let label = info.branch.clone().unwrap_or_else(|| "HEAD détachée".into());
    div()
        .flex()
        .items_center()
        .gap_1()
        .min_w_0()
        .font_family(theme::mono_family())
        .text_size(px(11.))
        .text_color(theme::muted())
        .child(div().min_w_0().truncate().child(label))
        .when(info.ahead > 0, |d| d.child(format!("↑{}", info.ahead)))
        .when(info.behind > 0, |d| d.child(format!("↓{}", info.behind)))
        .when(info.changes > 0, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .text_color(theme::accent())
                    .child(icons::icon("file-pen").size(px(10.)).text_color(theme::accent()))
                    .child(info.changes.to_string()),
            )
        })
}
