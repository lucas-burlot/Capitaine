//! The commit box: the message (written by Claude on request) and commit, push or sync.

use super::*;

impl GitPanel {
    pub(super) fn commit(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.commit_input.read(cx).value().to_string();
        let Some(status) = &self.status else { return };
        let all = status.staged.is_empty();
        let input = self.commit_input.clone();
        let Some(root) = self.root() else { return };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some("Commit…");
        self.message = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut text = git::commit(&root, &message, all, false)?;
                    match after {
                        After::Nothing => {}
                        After::Push => text = format!("{text} · {}", git::push(&root)?),
                        After::Sync => {
                            let (pulled, conflicts) = git::pull(&root)?;
                            if conflicts {
                                return Ok(format!("{text} · {pulled}"));
                            }
                            text = format!("{text} · {}", git::push(&root)?);
                        }
                    }
                    Ok::<_, String>(text)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match result {
                    Ok(text) => {
                        input.update(cx, |state, cx| state.set_value("", window, cx));
                        this.message = Some((true, text));
                    }
                    Err(error) => this.message = Some((false, error)),
                }
                this.refresh(cx);
                cx.emit(GitPanelEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn generate_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(root), Some(status)) = (self.root(), &self.status) else { return };
        let all = status.staged.is_empty();
        self.generating = true;
        self.message = None;
        cx.notify();
        let input = self.commit_input.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async move { git::ai::commit_message(&root, all) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.generating = false;
                match result {
                    Ok(text) => input.update(cx, |state, cx| state.set_value(text, window, cx)),
                    Err(error) => this.message = Some((false, error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_commit_box(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(status) = &self.status else { return div() };
        let staged = status.staged.len();
        let changes = status.unstaged.len();
        let label = if staged > 0 {
            format!("Commiter ({staged})")
        } else if changes > 0 {
            format!("Tout commiter ({changes})")
        } else {
            "Commiter".into()
        };
        let disabled = (staged == 0 && changes == 0) || !status.conflicts.is_empty() || self.busy.is_some();
        let has_remote = status.has_remote;
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_2()
            .py_2()
            .child(
                div()
                    .relative()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::line())
                    .bg(theme::bg())
                    .when(self.generating, |d| d.border_color(theme::accent().opacity(0.5)))
                    .child(div().pb_5().child(Textarea::new(&self.commit_input).appearance(false).text_size(px(13.))))
                    .child(div().absolute().bottom_1().right_1().child(if self.generating {
                        Spinner::new().xsmall().color(theme::accent()).into_any_element()
                    } else {
                        small_icon_button("generate", "sparkles", "Générer le message avec Claude")
                            .on_click(cx.listener(|this, _, window, cx| this.generate_message(window, cx)))
                            .into_any_element()
                    })),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .gap_1()
                    .child(
                        div()
                            .id("commit")
                            .flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .py_1()
                            .rounded_md()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .bg(theme::accent())
                            .text_color(theme::bg())
                            .map(|d| {
                                if disabled {
                                    d.opacity(0.4)
                                } else {
                                    d.cursor_pointer().hover(|d| d.bg(theme::accent_hover()))
                                }
                            })
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !disabled {
                                    this.commit(After::Nothing, window, cx);
                                }
                            })),
                    )
                    .when(has_remote, |d| {
                        d.child(
                            div()
                                .id("commit-menu")
                                .flex()
                                .items_center()
                                .px_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(theme::accent())
                                .text_color(theme::bg())
                                .when(disabled, |d| d.opacity(0.4))
                                .child(icons::icon("chevron-down").size(px(12.)).text_color(theme::bg()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !disabled {
                                        this.commit_menu = !this.commit_menu;
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(self.commit_menu, |d| {
                        let item = |id: &'static str, label: &'static str, after: After| {
                            div()
                                .id(id)
                                .px_2()
                                .py_1()
                                .cursor_pointer()
                                .text_size(px(12.))
                                .hover(|d| d.bg(theme::line()))
                                .child(label)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.commit_menu = false;
                                    this.commit(after, window, cx);
                                }))
                        };
                        d.child(
                            div()
                                .absolute()
                                .top_full()
                                .right_0()
                                .mt_1()
                                .w(px(200.))
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(theme::line())
                                .bg(theme::panel_2())
                                .shadow_lg()
                                .child(item("commit-push", "Commiter et pousser", After::Push))
                                .child(item("commit-sync", "Commiter et synchroniser", After::Sync)),
                        )
                    }),
            )
    }
}
