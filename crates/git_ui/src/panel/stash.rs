//! Stashes: saving changes aside (all, a file or a folder), listing, applying and dropping them.

use super::*;

impl GitPanel {
    pub(super) fn open_stash_file(&mut self, stash: &Stash, path: String, untracked: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        let reference = stash.reference.clone();
        let original = if untracked {
            Side::Empty
        } else {
            Side::Stash { reference: reference.clone(), part: StashPart::Base, path: path.clone() }
        };
        let modified = Side::Stash {
            reference,
            part: if untracked { StashPart::Untracked } else { StashPart::Changes },
            path: path.clone(),
        };
        let (name, _) = split_path(&path);
        cx.emit(GitPanelEvent::OpenDiff(Box::new(DiffRequest {
            key: format!("stash:{}:{path}", stash.hash),
            title: format!("{name} (stash)"),
            repo_root: root,
            path,
            original,
            modified,
            resolution: None,
        })));
    }

    pub(super) fn open_stash_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Message du stash (optionnel)"));
        let sub = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.save_stash(Vec::new(), cx);
            }
        });
        self._subscriptions.push(sub);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.stash_form = Some((input, true));
        cx.notify();
    }

    /// Stashes from the form, or (without it) the given paths alone, named after `label`.
    pub(super) fn save_stash(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.save_stash_named(paths, String::new(), cx);
    }

    pub(super) fn save_stash_named(&mut self, paths: Vec<String>, label: String, cx: &mut Context<Self>) {
        let (message, untracked) = match &self.stash_form {
            Some((input, untracked)) => (input.read(cx).value().to_string(), *untracked),
            None => (label, true),
        };
        self.stash_form = None;
        self.act("Stash…", cx, move |root| git::stash_push(root, &message, untracked, &paths));
    }

    pub(super) fn render_stashes(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.stashes.is_empty() {
            return None;
        }
        let open = !self.closed_sections.contains("stash");
        let stashes = self.stashes.clone();
        let root = self.root().unwrap_or_default();
        Some(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("section-stash")
                        .flex()
                        .items_center()
                        .gap_1()
                        .h(px(26.))
                        .px_2()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::muted())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.closed_sections.remove("stash") {
                                this.closed_sections.insert("stash");
                            }
                            cx.notify();
                        }))
                        .child(icons::icon(if open { "chevron-down" } else { "chevron-right" }).size(px(11.)))
                        .child("STASH")
                        .child(
                            div()
                                .rounded_full()
                                .bg(theme::line())
                                .px_1p5()
                                .text_size(px(10.))
                                .child(stashes.len().to_string()),
                        ),
                )
                .when(open, |d| {
                    d.children(stashes.into_iter().map(|stash| {
                        let key = format!("stash-open-{}", stash.hash);
                        let expanded = self.expanded_stash.contains(&stash.hash);
                        let files = if expanded { super_stash_files(&root, &stash) } else { Vec::new() };
                        let (s1, s2, s3, s4) = (stash.clone(), stash.clone(), stash.clone(), stash.clone());
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id(SharedString::from(key))
                                    .group("stash")
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .h(px(24.))
                                    .pl(px(22.))
                                    .pr_1()
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .hover(|d| d.bg(theme::panel_2()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.expanded_stash.remove(&s4.hash) {
                                            this.expanded_stash.insert(s4.hash.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(icons::icon("archive").size(px(11.)).text_color(theme::faint()))
                                    .child(div().flex_1().min_w_0().truncate().child(if stash.message.is_empty() {
                                        stash.reference.clone()
                                    } else {
                                        stash.message.clone()
                                    }))
                                    .when_some(stash.branch.clone(), |d, b| {
                                        d.child(div().text_size(px(11.)).text_color(theme::faint()).child(b))
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .invisible()
                                            .group_hover("stash", |d| d.visible())
                                            .child(
                                                small_icon_button(
                                                    SharedString::from(format!("apply-{}", stash.hash)),
                                                    "check",
                                                    "Appliquer (le stash reste dans la liste)",
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        let s = s1.clone();
                                                        this.act("Application du stash…", cx, move |root| {
                                                            git::stash_apply(root, &s, false).map(|(m, _)| m)
                                                        });
                                                    },
                                                )),
                                            )
                                            .child(
                                                small_icon_button(
                                                    SharedString::from(format!("pop-{}", stash.hash)),
                                                    "arrow-down",
                                                    "Appliquer et supprimer (pop)",
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        let s = s2.clone();
                                                        this.act("Application du stash…", cx, move |root| {
                                                            git::stash_apply(root, &s, true).map(|(m, _)| m)
                                                        });
                                                    },
                                                )),
                                            )
                                            .child(
                                                small_icon_button(
                                                    SharedString::from(format!("drop-{}", stash.hash)),
                                                    "delete",
                                                    "Supprimer ce stash",
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        let s = s3.clone();
                                                        this.act("Suppression du stash…", cx, move |root| {
                                                            git::stash_drop(root, &s)
                                                        });
                                                    },
                                                )),
                                            ),
                                    ),
                            )
                            .children(files.into_iter().map(|(path, untracked)| {
                                let (name, dir) = split_path(&path);
                                let (name, dir) = (name.to_string(), dir.to_string());
                                let s = stash.clone();
                                div()
                                    .id(SharedString::from(format!("stash-file-{}-{path}", stash.hash)))
                                    .flex()
                                    .gap_1p5()
                                    .h(px(22.))
                                    .items_center()
                                    .pl(px(40.))
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .hover(|d| d.bg(theme::panel_2()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_stash_file(&s, path.clone(), untracked, cx)
                                    }))
                                    .child(div().truncate().child(name))
                                    .child(div().truncate().text_size(px(11.)).text_color(theme::faint()).child(dir))
                            }))
                    }))
                }),
        )
    }
}

/// The files a stash holds (its untracked ones flagged), read on demand.
pub(super) fn super_stash_files(root: &str, stash: &Stash) -> Vec<(String, bool)> {
    let mut files: Vec<(String, bool)> =
        git::git(root, &["diff", "--name-only", "-z", &format!("{}^1", stash.reference), &stash.reference])
            .map(|s| s.split('\0').filter(|p| !p.is_empty()).map(|p| (p.to_string(), false)).collect())
            .unwrap_or_default();
    if let Some(untracked) = git::git(root, &["ls-tree", "-r", "--name-only", "-z", &format!("{}^3", stash.reference)])
    {
        files.extend(untracked.split('\0').filter(|p| !p.is_empty()).map(|p| (p.to_string(), true)));
    }
    files
}
