//! The sidebar: projects with their branch and agents, and the page buttons.

use super::*;

impl Workspace {
    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let projects: Vec<Project> = self.projects.list().to_vec();
        let waiting =
            self.panes.values().filter(|p| p.agent.as_ref().is_some_and(|a| a.state == AgentState::Blocked)).count();
        let working =
            self.panes.values().filter(|p| p.agent.as_ref().is_some_and(|a| a.state == AgentState::Working)).count();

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
                    .flex()
                    .h_8()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .pl_3()
                    .pr_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::muted())
                            .child("PROJETS"),
                    )
                    .child(
                        icon_button("add-project", "folder-plus", "Ajouter un projet")
                            .on_click(cx.listener(|this, _, window, cx| this.add_project(&AddProject, window, cx))),
                    ),
            )
            .child(
                div()
                    .id("project-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_2()
                    .pb_2()
                    .children(projects.iter().map(|project| self.render_project(project, cx)))
                    .when(projects.is_empty(), |this| {
                        this.child(
                            div()
                                .px_2()
                                .py_3()
                                .text_size(px(12.))
                                .text_color(theme::faint())
                                .child("Aucun projet. Ajoute un dossier pour commencer."),
                        )
                    }),
            )
            .child(self.render_page_nav(cx))
            .when(waiting + working > 0, |this| {
                this.child(
                    div()
                        .flex()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(theme::line())
                        .text_size(px(11.))
                        .when(waiting > 0, |this| {
                            this.child(div().text_color(theme::waiting()).child(format!("{waiting} en attente")))
                        })
                        .when(working > 0, |this| {
                            this.child(div().text_color(theme::working()).child(format!("{working} au travail")))
                        }),
                )
            })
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

    pub(super) fn render_page_nav(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(project) = self.active_project() else { return div().into_any_element() };
        let running = self.docker_page.as_ref().map(|(p, _)| p.read(cx).running_for(&project.path)).unwrap_or(0);
        let item = |id: &'static str,
                    icon: &'static str,
                    label: &'static str,
                    page: Page,
                    badge: Option<String>,
                    cx: &mut Context<Self>| {
            let open = self.page == Some(page);
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .text_size(px(13.))
                .when(open, |d| d.bg(theme::panel_2()).text_color(theme::fg()))
                .when(!open, |d| d.text_color(theme::muted()).hover(|d| d.bg(theme::panel_2()).text_color(theme::fg())))
                .child(icons::icon(icon).size(px(14.)).text_color(if open { theme::accent() } else { theme::muted() }))
                .child(div().flex_1().child(label))
                .when_some(badge, |d, b| {
                    d.child(
                        div()
                            .rounded_full()
                            .px_1p5()
                            .bg(theme::done().opacity(0.15))
                            .text_size(px(11.))
                            .text_color(theme::done())
                            .child(b),
                    )
                })
                .on_click(cx.listener(move |this, _, window, cx| this.toggle_page(page, window, cx)))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px_2()
            .py_1p5()
            .border_t_1()
            .border_color(theme::line())
            .child(item("page-claude", "sparkles", "Skills et agents", Page::ClaudeConfig, None, cx))
            .child(item(
                "page-docker",
                "container",
                "Docker",
                Page::Docker,
                (running > 0).then(|| running.to_string()),
                cx,
            ))
            .into_any_element()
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
        // Paramètres is the app's; the other pages are the active project's.
        if page == Page::Settings {
            return Some(self.render_settings(window, cx));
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
        let urgent = if panes.iter().any(|p| p.agent.as_ref().is_some_and(|a| a.state == AgentState::Blocked)) {
            Some(AgentState::Blocked)
        } else if panes.iter().any(|p| p.agent.as_ref().is_some_and(|a| a.state == AgentState::Working)) {
            Some(AgentState::Working)
        } else {
            None
        };
        let id = project.id.clone();
        let initial: String = project.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let branch = self.branches.get(&project.id).cloned();
        let count = panes.len();

        let row = div()
            .id(SharedString::from(format!("project-{}", project.id)))
            .flex()
            .items_center()
            .gap_2()
            .mb(px(2.))
            .px_2()
            .py(px(6.))
            .rounded_md()
            .cursor_pointer()
            .text_color(if active { theme::fg() } else { theme::muted() })
            .when(active, |this| this.bg(theme::panel_2()))
            .hover(|this| this.bg(theme::panel_2()).text_color(theme::fg()))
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
                    .size_5()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .bg(if active { theme::accent() } else { theme::line() })
                    .text_color(if active { theme::bg() } else { theme::muted() })
                    .child(initial),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(match self.rename_field(&RenameTarget::Project(project.id.clone()), cx) {
                        Some(field) => field,
                        None => div().truncate().text_size(px(13.)).child(project.name.clone()).into_any_element(),
                    })
                    .when_some(branch, |this, info| {
                        let id = id.clone();
                        this.child(
                            div()
                                .id(SharedString::from(format!("branch-line-{id}")))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.select_project(&id, window, cx);
                                    this.right_open = true;
                                    this.schedule_save(cx);
                                    cx.notify();
                                }))
                                .child(render_branch(&info)),
                        )
                    }),
            )
            .when_some(urgent, |this, state| this.child(status_dot(state, None)))
            .when(unread, |this| this.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(theme::accent())))
            .when(count > 0, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(icons::icon("square-terminal").size(px(10.)).text_color(theme::faint()))
                        .child(count.to_string()),
                )
            })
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

        div().child(row).children(panes.into_iter().filter_map(|pane| {
            let agent = pane.agent.as_ref()?;
            Some(self.render_agent(pane, agent, cx))
        }))
    }

    /// An agent under its project: its state, the question it waits on, its subagents.
    pub(super) fn render_agent(
        &self,
        pane: &Pane,
        agent: &AgentSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let pane_id = pane.id.clone();
        let name = agent_status::display_name(&agent.app);
        let label = format!("{name} · {}", pane.label());
        let title = pane.label();
        let entity = cx.entity();
        let elapsed = agent.since.elapsed().as_secs();
        let state = agent_status::state_label(agent.state, agent.kind);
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

        div()
            .id(SharedString::from(format!("agent-{pane_id}")))
            .ml_4()
            .mb(px(2.))
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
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
                move |menu, _, _| {
                    let (e1, e2, id1, id2, title) =
                        (entity.clone(), entity.clone(), pane_id.clone(), pane_id.clone(), title.clone());
                    menu.item(PopupMenuItem::new("Renommer").on_click(move |_, window, cx| {
                        e1.update(cx, |this, cx| {
                            this.start_rename(RenameTarget::Agent(id1.clone()), title.clone(), window, cx)
                        })
                    }))
                    .item(
                        PopupMenuItem::new("Aller à l’agent")
                            .on_click(move |_, window, cx| e2.update(cx, |this, cx| this.focus_pane(&id2, window, cx))),
                    )
                }
            })
            .child(
                div().flex().items_center().gap_1p5().child(status_dot(agent.state, agent.kind)).child(
                    match self.rename_field(&RenameTarget::Agent(pane_id.clone()), cx) {
                        Some(field) => field,
                        None => div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(theme::fg())
                            .child(label)
                            .into_any_element(),
                    },
                ),
            )
            .child(div().pl(px(14.)).text_size(px(11.)).text_color(tone).child(state_line))
            .when_some(message, |this, msg| {
                this.child(div().pl(px(14.)).text_size(px(11.)).text_color(theme::muted()).line_clamp(2).child(msg))
            })
            .children(agent.children.iter().map(|child| {
                let depth = child.id.matches('/').count();
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl(px(14. + 10. * depth as f32))
                    .text_size(px(11.))
                    .text_color(theme::muted())
                    .child("↳")
                    .child(status_dot(child.state, child.kind))
                    .child(div().truncate().child(child.title.clone().unwrap_or_else(|| "Sous-agent".into())))
            }))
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

pub(super) fn status_dot(state: AgentState, kind: Option<BlockKind>) -> impl IntoElement {
    let label = agent_status::state_label(state, kind);
    div()
        .size(px(8.))
        .flex_shrink_0()
        .rounded_full()
        .bg(state_color(state))
        .when(state == AgentState::Idle, |d| d.bg(transparent_black()).border_1().border_color(theme::faint()))
        .id(SharedString::from(label))
}

pub(super) fn render_branch(info: &BranchInfo) -> impl IntoElement {
    let label = info.branch.clone().unwrap_or_else(|| "HEAD détachée".into());
    div()
        .flex()
        .items_center()
        .gap_1()
        .min_w_0()
        .text_size(px(11.))
        .text_color(theme::faint())
        .child(icons::icon("git-branch").size(px(10.)).text_color(theme::faint()))
        .child(div().min_w_0().truncate().child(label))
        .when(info.ahead > 0, |d| d.child(format!("↑{}", info.ahead)))
        .when(info.behind > 0, |d| d.child(format!("↓{}", info.behind)))
        .when(info.changes > 0, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .text_color(theme::muted())
                    .child(icons::icon("file-pen").size(px(9.)).text_color(theme::muted()))
                    .child(info.changes.to_string()),
            )
        })
}
