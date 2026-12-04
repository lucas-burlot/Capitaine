//! Merging a branch into another: the confirmation (commits, fast-forward), then the
//! follow-up (push the target, delete the merged branch).

use super::*;

impl GitPanel {
    /// Asks before merging `source` into `target`, with what it would bring.
    pub(super) fn open_merge(&mut self, source: String, target: String, cx: &mut Context<Self>) {
        self.branch_picker = None;
        self.merge_into = false;
        self.merge = Some(MergeDialog {
            source: source.clone(),
            target: target.clone(),
            preview: None,
            fast_forward: UiState::load().merge_fast_forward,
        });
        cx.notify();
        let Some(root) = self.root() else { return };
        cx.spawn(async move |this, cx| {
            let (s, t) = (source.clone(), target.clone());
            let preview = cx.background_executor().spawn(async move { git::merge_preview(&root, &s, &t) }).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(dialog) = &mut this.merge
                    && dialog.source == source
                    && dialog.target == target
                {
                    dialog.preview = Some(preview);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn run_merge(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.merge.take() else { return };
        let Some(root) = self.root() else { return };
        let fast_forward = dialog.fast_forward;
        UiState::update(|s| s.merge_fast_forward = fast_forward);
        self.busy = Some("Merge…");
        self.message = None;
        self.merged = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { git::merge_branch(&root, &dialog.source, &dialog.target, fast_forward) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(outcome) => {
                        this.message = Some((true, outcome.message));
                        this.merged = outcome.done;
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

    /// After a merge: deletes the merged branch, and the remote branch it tracked.
    pub(super) fn delete_merged(&mut self, cx: &mut Context<Self>) {
        let Some(done) = self.merged.clone() else { return };
        let Some(root) = self.root() else { return };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some("Suppression de la branche…");
        self.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let name = done.source.clone();
            let also_remote = done.source_upstream.is_some();
            let result =
                cx.background_executor().spawn(async move { git::delete_branch(&root, &name, also_remote) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(message) => {
                        this.message = Some((true, message));
                        if let Some(merged) = &mut this.merged {
                            merged.deleted = true;
                        }
                    }
                    Err(error) => this.message = Some((false, error)),
                }
                this.refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// "Merger source dans target ?", with the commits it brings and the fast-forward choice.
    pub(super) fn render_merge_dialog(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let dialog = self.merge.clone()?;
        let status = self.status.clone().unwrap_or_default();
        let switching = status.branch.as_deref() != Some(dialog.target.as_str());
        let uncommitted = status.staged.len()
            + status.conflicts.len()
            + status.unstaged.iter().filter(|c| c.kind != ChangeKind::Untracked).count();
        let blocked = (switching && uncommitted > 0) || status.operation.is_some();
        let preview = dialog.preview.clone();
        let up_to_date = matches!(preview, Some(Ok(p)) if p.commits == 0);
        let can_merge = matches!(preview, Some(Ok(_))) && !up_to_date && !blocked;
        let can_ff = matches!(preview, Some(Ok(p)) if p.can_fast_forward) && !up_to_date;
        let (source, target) = (dialog.source.clone(), dialog.target.clone());
        let summary = match &preview {
            None => "Lecture des commits…".to_string(),
            Some(Err(error)) => error.clone(),
            Some(Ok(_)) if up_to_date => format!("Rien à merger : {target} contient déjà tout {source}."),
            Some(Ok(p)) => format!(
                "{} de {source} à intégrer.",
                if p.commits > 1 { format!("{} commits", p.commits) } else { "1 commit".into() }
            ),
        };
        let warning = |text: String| {
            div()
                .flex()
                .gap_1p5()
                .rounded_sm()
                .border_1()
                .border_color(theme::waiting().opacity(0.3))
                .bg(theme::waiting().opacity(0.08))
                .px_2()
                .py_1p5()
                .text_size(px(12.))
                .text_color(theme::waiting())
                .child(icons::icon("triangle-alert").size(px(12.)).text_color(theme::waiting()))
                .child(div().min_w_0().child(text))
        };
        Some(
            div()
                .mx_2()
                .mb_2()
                .flex()
                .flex_col()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(theme::line())
                .bg(theme::panel_2())
                .p_3()
                .text_size(px(13.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(icons::icon("git-merge").size(px(14.)).text_color(theme::accent()))
                        .child(div().min_w_0().child(format!("Merger {source} dans {target}"))),
                )
                .child(div().text_size(px(12.)).text_color(if matches!(preview, Some(Err(_))) { theme::danger() } else { theme::muted() }).child(summary))
                .when(switching && !blocked, |d| d.child(div().text_size(px(12.)).text_color(theme::muted()).child(format!("Capitaine passera d’abord sur {target}."))))
                .when(status.operation.is_some(), |d| d.child(warning("Termine ou annule d’abord l’opération en cours.".into())))
                .when(status.operation.is_none() && switching && uncommitted > 0, |d| {
                    d.child(warning(format!("Il faut passer sur {target} : commite ou stashe d’abord tes {uncommitted} modification{} en cours.", if uncommitted > 1 { "s" } else { "" })))
                })
                .when(can_ff, |d| {
                    d.child(
                        div()
                            .id("merge-ff")
                            .flex()
                            .items_start()
                            .gap_2()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(theme::muted())
                            .child(div().mt(px(2.)).size(px(12.)).flex_shrink_0().rounded_sm().border_1().border_color(theme::faint()).when(dialog.fast_forward, |d| d.bg(theme::accent()).border_color(theme::accent())))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child("Avance rapide, sans commit de merge")
                                    .child(div().text_size(px(11.)).text_color(theme::faint()).child(format!("{target} n’a pas bougé depuis : ses commits suivront simplement ceux de {source}."))),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(dialog) = &mut this.merge {
                                    dialog.fast_forward = !dialog.fast_forward;
                                }
                                cx.notify();
                            })),
                    )
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_1()
                        .child(pill("merge-back", "Retour", false).on_click(cx.listener(|this, _, _, cx| {
                            this.merge = None;
                            cx.notify();
                        })))
                        .child(
                            pill("merge-confirm", "Merger", true)
                                .when(!can_merge, |d| d.opacity(0.4))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if can_merge {
                                        this.run_merge(cx);
                                    }
                                })),
                        ),
                ),
        )
    }

    /// After a merge: push the branch that received it, delete the merged one (and its remote
    /// branch). Goes once both are done, dismissed, or another branch is checked out.
    pub(super) fn render_merge_follow_up(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let merged = self.merged.clone()?;
        let status = self.status.clone()?;
        if status.branch.as_deref() != Some(merged.target.as_str()) || status.operation.is_some() {
            return None;
        }
        let can_push = status.has_remote && (status.upstream.is_none() || status.ahead > 0);
        let can_delete = merged.source_is_local && !merged.deleted;
        if !can_push && !can_delete {
            return None;
        }
        let busy = self.busy.is_some();
        Some(
            div()
                .mx_2()
                .mt_2()
                .flex()
                .flex_col()
                .gap_1p5()
                .rounded_md()
                .border_1()
                .border_color(theme::done().opacity(0.3))
                .bg(theme::done().opacity(0.08))
                .px_2p5()
                .py_2()
                .text_size(px(12.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_1p5()
                        .text_color(theme::done())
                        .child(icons::icon("git-merge").size(px(13.)).text_color(theme::done()))
                        .child(div().flex_1().min_w_0().child(format!(
                            "{} mergée dans {}{}",
                            merged.source,
                            merged.target,
                            if merged.deleted { " · branche supprimée" } else { "" }
                        )))
                        .child(small_icon_button("merge-dismiss", "close", "Fermer").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.merged = None;
                                cx.notify();
                            },
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .pl(px(19.))
                        .when(can_push, |d| {
                            let tip: SharedString = match &status.upstream {
                                Some(u) => format!("Pousser vers {u}").into(),
                                None => "Publier la branche sur le dépôt distant".into(),
                            };
                            d.child(
                                pill("merge-push", format!("Pousser {}", merged.target), true)
                                    .when(busy, |d| d.opacity(0.5))
                                    .tooltip(move |window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| this.act("Envoi…", cx, git::push))),
                            )
                        })
                        .when(can_delete, |d| {
                            let label = match &merged.source_upstream {
                                Some(u) => format!("Supprimer {} (et {u})", merged.source),
                                None => format!("Supprimer {}", merged.source),
                            };
                            d.child(
                                pill("merge-delete", label, false)
                                    .when(busy, |d| d.opacity(0.5))
                                    .on_click(cx.listener(|this, _, _, cx| this.delete_merged(cx))),
                            )
                        }),
                ),
        )
    }
}
