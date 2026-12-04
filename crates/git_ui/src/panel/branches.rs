//! The branch line at the top, and the picker: switch, create, or merge a branch.

use super::*;

impl GitPanel {
    pub(super) fn open_branch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Changer de branche, ou nommer une nouvelle…"));
        let sub = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => {
                let query = input.read(cx).value().trim().to_string();
                let exact =
                    this.branch_picker.as_ref().and_then(|(_, list)| list.iter().find(|b| b.name == query).cloned());
                match exact {
                    Some(branch) => this.switch_to(branch.name, cx),
                    None if !query.is_empty() => this.create_branch(query, cx),
                    None => {}
                }
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        self._subscriptions.push(sub);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.branch_picker = Some((input, Vec::new()));
        let Some(root) = self.root() else { return };
        cx.spawn(async move |this, cx| {
            let list = cx.background_executor().spawn(async move { git::branches(&root).unwrap_or_default() }).await;
            let _ = this.update(cx, |this, cx| {
                if let Some((_, branches)) = &mut this.branch_picker {
                    *branches = list;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn switch_to(&mut self, name: String, cx: &mut Context<Self>) {
        self.branch_picker = None;
        self.act("Changement de branche…", cx, move |root| git::switch_branch(root, &name));
    }

    pub(super) fn create_branch(&mut self, name: String, cx: &mut Context<Self>) {
        self.branch_picker = None;
        self.act("Création de la branche…", cx, move |root| git::create_branch(root, &name, None));
    }

    pub(super) fn render_header(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(status) = self.status.clone() else { return div() };
        let branch = status.branch.clone().unwrap_or_else(|| "HEAD détachée".into());
        let sync = if status.upstream.is_none() && status.branch.is_some() && status.has_remote {
            Some(
                pill("publish", "Publier", true)
                    .on_click(cx.listener(|this, _, _, cx| this.act("Publication…", cx, git::push)))
                    .into_any_element(),
            )
        } else if status.ahead > 0 && status.behind > 0 {
            Some(
                pill("sync", format!("↓{} ↑{} Synchroniser", status.behind, status.ahead), true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act("Synchronisation…", cx, |root| {
                            let (pulled, conflicts) = git::pull(root)?;
                            if conflicts {
                                return Ok(pulled);
                            }
                            Ok(format!("{pulled} · {}", git::push(root)?))
                        })
                    }))
                    .into_any_element(),
            )
        } else {
            None
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_2()
            .border_b_1()
            .border_color(theme::line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("branch")
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(theme::panel_2()))
                            .tooltip({
                                let tip: SharedString = match &status.upstream {
                                    Some(u) => format!("Suit {u}\nClic : changer de branche ou en créer une").into(),
                                    None => "Pas de branche distante\nClic : changer de branche ou en créer une".into(),
                                };
                                move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                                }
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.merge_into = false;
                                this.merge = None;
                                if this.branch_picker.take().is_none() {
                                    this.open_branch_picker(window, cx);
                                }
                                cx.notify();
                            }))
                            .child(icons::icon("git-branch").size(px(13.)).text_color(theme::accent()))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(branch),
                            )
                            .child(icons::icon("chevron-down").size(px(11.))),
                    )
                    .when(status.upstream.is_some(), |d| {
                        d.child(pill("pull", format!("↓{}", status.behind), status.behind > 0).on_click(cx.listener(
                            |this, _, _, cx| this.act("Récupération…", cx, |root| git::pull(root).map(|(m, _)| m)),
                        )))
                        .child(
                            pill("push", format!("↑{}", status.ahead), status.ahead > 0)
                                .on_click(cx.listener(|this, _, _, cx| this.act("Envoi…", cx, git::push))),
                        )
                    })
                    .child(
                        small_icon_button(
                            "refresh",
                            "refresh-cw",
                            "Rafraîchir et récupérer les branches distantes (fetch)",
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.status.as_ref().is_some_and(|s| s.has_remote) {
                                this.act("Fetch…", cx, git::fetch);
                            } else {
                                this.refresh(cx);
                            }
                        })),
                    ),
            )
            .children(sync)
    }

    pub(super) fn render_branch_picker(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let (input, branches) = self.branch_picker.clone()?;
        let query = input.read(cx).value().trim().to_lowercase();
        let current = self.status.as_ref().and_then(|s| s.branch.clone());
        let merge_into = self.merge_into && current.is_some();
        let matches: Vec<Branch> = branches
            .iter()
            .filter(|b| query.is_empty() || b.name.to_lowercase().contains(&query))
            // "Merger dans…": the other local branches.
            .filter(|b| !merge_into || (!b.remote && !b.current))
            .take(40)
            .cloned()
            .collect();
        let exact = branches.iter().any(|b| b.name.to_lowercase() == query);
        let typed = input.read(cx).value().trim().to_string();
        let footer = current.clone().map(|current| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .border_t_1()
                .border_color(theme::line())
                .text_size(px(11.))
                .text_color(theme::faint())
                .child(div().flex_1().truncate().child(if merge_into {
                    format!("Merger {current} dans quelle branche ?")
                } else {
                    "Clic : basculer · Entrée : créer".to_string()
                }))
                .child(
                    pill(
                        "merge-into",
                        if merge_into { "Retour".to_string() } else { "Merger dans…".to_string() },
                        false,
                    )
                    .when(!merge_into, |d| d.child(icons::icon("git-merge").size(px(11.))))
                    .tooltip({
                        let tip: SharedString = format!("Merger {current} dans une autre branche").into();
                        move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.merge_into = !this.merge_into;
                        cx.notify();
                    })),
                )
        });
        Some(
            div()
                .mx_2()
                .mb_2()
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(theme::line())
                .bg(theme::panel_2())
                .child(div().p_1().child(Input::new(&input).small()))
                .when(!typed.is_empty() && !exact && !merge_into, |d| {
                    let name = typed.clone();
                    d.child(
                        div()
                            .id("create-branch")
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(theme::accent())
                            .hover(|d| d.bg(theme::line()))
                            .child(format!("+ Créer la branche « {typed} »"))
                            .on_click(cx.listener(move |this, _, _, cx| this.create_branch(name.clone(), cx))),
                    )
                })
                .child(div().id("branches").max_h(px(260.)).overflow_y_scroll().children(matches.into_iter().map(
                    |branch| {
                        let name = branch.name.clone();
                        let merge = branch.name.clone();
                        let is_current = branch.current;
                        let target = current.clone().unwrap_or_default();
                        div()
                            .id(SharedString::from(format!("branch-{}", branch.name)))
                            .group("branch-row")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .hover(|d| d.bg(theme::line()))
                            .on_click(cx.listener({
                                let current = current.clone();
                                move |this, _, _, cx| match (&current, merge_into) {
                                    (Some(current), true) => this.open_merge(current.clone(), name.clone(), cx),
                                    _ => this.switch_to(name.clone(), cx),
                                }
                            }))
                            .child(
                                icons::icon(if branch.remote { "globe" } else { "git-branch" })
                                    .size(px(11.))
                                    .text_color(if is_current { theme::accent() } else { theme::faint() }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(if is_current { theme::accent() } else { theme::fg() })
                                            .child(branch.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(theme::faint())
                                            .child(branch.subject.clone()),
                                    ),
                            )
                            .when(!is_current && current.is_some() && !merge_into, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("merge-{}", branch.name)))
                                        .invisible()
                                        .group_hover("branch-row", |d| d.visible())
                                        .px_1p5()
                                        .rounded_sm()
                                        .text_size(px(11.))
                                        .text_color(theme::muted())
                                        .hover(|d| d.bg(theme::panel()).text_color(theme::fg()))
                                        .tooltip({
                                            let tip: SharedString = format!("Merger {merge} dans {target}").into();
                                            move |window, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                                    .build(window, cx)
                                            }
                                        })
                                        .child("Merger")
                                        .on_click(cx.listener({
                                            let merge = branch.name.clone();
                                            let target = target.clone();
                                            move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.open_merge(merge.clone(), target.clone(), cx);
                                            }
                                        })),
                                )
                            })
                    },
                )))
                .when(matches_empty_hint(merge_into, &branches), |d| {
                    d.child(
                        div()
                            .px_2()
                            .py_1()
                            .text_size(px(12.))
                            .text_color(theme::faint())
                            .child("Aucune autre branche locale."),
                    )
                })
                .children(footer),
        )
    }
}

/// "Merger dans…" with no other local branch to offer.
pub(super) fn matches_empty_hint(merge_into: bool, branches: &[Branch]) -> bool {
    merge_into && !branches.is_empty() && !branches.iter().any(|b| !b.remote && !b.current)
}
