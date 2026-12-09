//! The right panel: the file explorer and the Git panel of the active project.

use super::*;

impl Workspace {
    /// The project's Git panel, made the first time.
    pub(super) fn git_panel(
        &mut self,
        project_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<GitPanel>> {
        let path = self.projects.get(project_id)?.path.clone();
        Some(self.git_panel_at(project_id, project_id, path, window, cx))
    }

    /// The Git panel of a folder: the project's own (keyed by its id), or an isolated copy of it
    /// (keyed `<project id>#<folder>`), made the first time.
    pub(super) fn git_panel_at(
        &mut self,
        key: &str,
        project_id: &str,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<GitPanel> {
        if let Some((panel, _)) = self.git_panels.get(key) {
            return panel.clone();
        }
        let panel = cx.new(|cx| GitPanel::new(path, window, cx));
        let (id, key_owned) = (project_id.to_string(), key.to_string());
        let subscription =
            cx.subscribe_in(&panel, window, move |this, _, event: &GitPanelEvent, window, cx| match event {
                GitPanelEvent::OpenDiff(request) if this.page == Some(Page::Review) => {
                    this.show_review_diff(&key_owned, request, window, cx)
                }
                GitPanelEvent::OpenDiff(request) => this.open_diff(&id, request, window, cx),
                GitPanelEvent::Changed => this.refresh_branch(&id, cx),
            });
        self.git_panels.insert(key.to_string(), (panel.clone(), subscription));
        panel
    }

    pub(super) fn refresh_branch(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let Some(path) = self.projects.get(project_id).map(|p| p.path.clone()) else { return };
        let id = project_id.to_string();
        cx.spawn(async move |this, cx| {
            let info = cx.background_executor().spawn(async move { git::branch_info(&path) }).await;
            let _ = this.update(cx, |this, cx| {
                match info {
                    Some(info) => this.branches.insert(id, info),
                    None => this.branches.remove(&id),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn explorer(
        &mut self,
        project_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FileExplorer>> {
        if let Some((explorer, _)) = self.explorers.get(project_id) {
            return Some(explorer.clone());
        }
        let path = self.projects.get(project_id)?.path.clone();
        let explorer = cx.new(|cx| FileExplorer::new(std::path::PathBuf::from(path), window, cx));
        let id = project_id.to_string();
        let subscription =
            cx.subscribe_in(&explorer, window, move |this, _, event: &ExplorerEvent, window, cx| match event {
                ExplorerEvent::OpenFile(path) => this.open_file(&id, path.clone(), window, cx),
                ExplorerEvent::Moved { from, to } => this.files_moved(from, to.as_deref(), window, cx),
                ExplorerEvent::InsertPath(path) => this.insert_path(path, window, cx),
            });
        self.explorers.insert(project_id.to_string(), (explorer.clone(), subscription));
        Some(explorer)
    }

    pub(super) fn render_right_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The home screen and the review take the whole width.
        let open = self.right_open && !matches!(self.page, Some(Page::Home | Page::Review));
        let project = self.active_project.clone();
        let view = self.right_view;
        // Panels not shown stop polling (the review's is shown by the review).
        let reviewed = self.review.panel_key.clone().filter(|_| self.page == Some(Page::Review));
        for (id, (panel, _)) in &self.git_panels {
            let visible = (open && view == RightView::Git && project.as_deref() == Some(id.as_str()))
                || reviewed.as_deref() == Some(id.as_str());
            panel.update(cx, |panel, cx| panel.set_visible(visible, cx));
        }
        for (id, (explorer, _)) in &self.explorers {
            let visible = open && view == RightView::Files && project.as_deref() == Some(id.as_str());
            explorer.update(cx, |explorer, cx| explorer.set_visible(visible, cx));
        }
        if !open {
            return None;
        }
        let project = project?;
        let front_chat = self.front_chat();
        // No chat in front: nothing to plan, the files show instead.
        let view = if view == RightView::Plan && front_chat.is_none() { RightView::Files } else { view };
        let panel: AnyElement = match view {
            RightView::Plan => self.render_plan(front_chat.clone()?, cx),
            RightView::Git => {
                let panel = self.git_panel(&project, window, cx)?;
                panel.update(cx, |panel, cx| panel.set_visible(true, cx));
                panel.into_any_element()
            }
            RightView::Files => {
                let explorer = self.explorer(&project, window, cx)?;
                explorer.update(cx, |explorer, cx| explorer.set_visible(true, cx));
                explorer.into_any_element()
            }
        };
        let tab =
            |id: &'static str, icon: &'static str, label: &'static str, which: RightView, cx: &mut Context<Self>| {
                let active = view == which;
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .h(px(30.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .when(active, |d| d.bg(theme::raised()).text_color(theme::fg()))
                    .when(!active, |d| {
                        d.text_color(theme::muted()).hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
                    })
                    .child(icons::icon(icon).size(px(13.)).text_color(if active {
                        theme::accent()
                    } else {
                        theme::muted()
                    }))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.right_view = which;
                        this.schedule_save(cx);
                        cx.notify();
                    }))
            };
        let plan_tab = front_chat.is_some().then(|| tab("right-plan", "list-checks", "Plan", RightView::Plan, cx));
        let files_tab = tab("right-files", "folder-open", "Fichiers", RightView::Files, cx);
        // How many files changed, like the sidebar's branch line.
        let changes = self.branches.get(&project).map(|b| b.changes).unwrap_or(0);
        let git_tab = tab("right-git", "git-branch", "Git", RightView::Git, cx).when(changes > 0, |d| {
            d.child(
                div()
                    .rounded_full()
                    .px_1p5()
                    .bg(theme::accent().opacity(0.15))
                    .text_size(px(10.))
                    .text_color(theme::accent())
                    .child(if changes > 999 { "999+".to_string() } else { changes.to_string() }),
            )
        });
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .h_full()
                .w(self.right_width)
                .bg(theme::panel())
                .border_l_1()
                .border_color(theme::line())
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1()
                        .h(px(44.))
                        .px(px(10.))
                        .border_b_1()
                        .border_color(theme::line())
                        .child(git_tab)
                        .child(files_tab)
                        .children(plan_tab)
                        .child(div().flex_1())
                        .when(view == RightView::Git, |d| {
                            d.child(
                                icon_button("open-review", "maximize", "Revue Git en plein écran")
                                    .on_click(cx.listener(|this, _, window, cx| this.open_review(window, cx))),
                            )
                        })
                        .child(icon_button("close-right", "close", "Fermer le panneau").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.right_open = false;
                                this.schedule_save(cx);
                                cx.notify();
                            },
                        ))),
                )
                .child(div().flex_1().min_h_0().child(panel))
                .child(
                    div()
                        .id("right-resize")
                        .absolute()
                        .top_0()
                        .left(px(-3.))
                        .w(px(6.))
                        .h_full()
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.resizing_right = true;
                                cx.stop_propagation();
                            }),
                        ),
                )
                .into_any_element(),
        )
    }
}
