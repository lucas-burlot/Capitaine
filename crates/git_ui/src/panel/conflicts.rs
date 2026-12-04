//! A merge or rebase in progress, and its conflicts: keep a side, or have Claude propose a
//! resolution to review.

use super::*;

impl GitPanel {
    pub(super) fn resolve_with_ai(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        self.resolutions.insert(path.clone(), Resolution::Working);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let r = root.clone();
            let result = cx.background_executor().spawn(async move { git::ai::resolve_conflict(&r, &p) }).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((content, explanation)) => {
                        this.resolutions.insert(path.clone(), Resolution::Ready(content.clone(), explanation));
                        this.review_resolution(&path, cx);
                    }
                    Err(error) => {
                        this.resolutions.insert(path.clone(), Resolution::Failed(error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn review_resolution(&mut self, path: &str, cx: &mut Context<Self>) {
        let (Some(root), Some(Resolution::Ready(content, explanation))) =
            (self.root(), self.resolutions.get(path).cloned())
        else {
            return;
        };
        if !explanation.is_empty() {
            self.message = Some((true, explanation));
        }
        let (name, _) = split_path(path);
        cx.emit(GitPanelEvent::OpenDiff(Box::new(DiffRequest {
            key: format!("resolution::{path}"),
            title: format!("{name} (proposition de Claude)"),
            repo_root: root,
            path: path.to_string(),
            original: Side::Worktree(path.to_string()),
            modified: Side::Text(content.clone()),
            resolution: Some(content),
        })));
    }

    /// The resolution was accepted in its diff tab: write it and stage the file.
    pub fn accept_resolution(&mut self, path: String, content: String, cx: &mut Context<Self>) {
        self.resolutions.remove(&path);
        self.act("Application…", cx, move |root| {
            git::write_resolution(root, &path, &content).map(|_| format!("Résolution appliquée : {path}"))
        });
    }

    pub fn reject_resolution(&mut self, path: String, cx: &mut Context<Self>) {
        self.resolutions.remove(&path);
        cx.notify();
    }

    pub(super) fn render_operation(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let status = self.status.clone()?;
        let (operation, label) = status.operation.clone()?;
        let conflicts: Vec<String> = status.conflicts.iter().map(|c| c.path.clone()).collect();
        let remaining = conflicts.len();
        Some(
            div()
                .mx_2()
                .mt_2()
                .flex()
                .flex_col()
                .gap_1p5()
                .rounded_md()
                .border_1()
                .border_color(theme::waiting().opacity(0.4))
                .bg(theme::waiting().opacity(0.06))
                .px_2p5()
                .py_2()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(format!("{} en cours", operation.label())),
                )
                .child(div().truncate().text_size(px(11.)).text_color(theme::muted()).child(label))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .when(remaining > 0, |d| {
                            d.child(
                                pill("resolve-all", "Résoudre avec l’IA", true)
                                    .child(icons::icon("sparkles").size(px(12.)).text_color(theme::accent()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        for path in conflicts.clone() {
                                            if !this.resolutions.contains_key(&path) {
                                                this.resolve_with_ai(path, cx);
                                            }
                                        }
                                    })),
                            )
                        })
                        .child(pill("abort", "Annuler", false).on_click(cx.listener(|this, _, _, cx| {
                            this.act("Annulation…", cx, |root| git::finish_operation(root, true).map(|(m, _)| m))
                        })))
                        .child(
                            pill(
                                "continue",
                                if operation == git::Operation::Merge {
                                    "Créer le commit de fusion"
                                } else {
                                    "Continuer"
                                },
                                remaining == 0,
                            )
                            .when(remaining > 0, |d| d.opacity(0.5))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if remaining == 0 {
                                    this.act("Suite…", cx, |root| git::finish_operation(root, false).map(|(m, _)| m));
                                }
                            })),
                        ),
                ),
        )
    }
}
