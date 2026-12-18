//! The branch's pull request on GitHub, through `gh`: opening one (its description written by
//! Claude on request), its checks and its review, handing Claude what failed or what reviewers said,
//! and merging it.

use git::github::{self, CheckState, GitHub, MergeMethod, PrState, PullRequest, Review};

use super::*;

/// How often the pull request is read again while the panel shows: checks move on their own.
pub(super) const PR_EVERY: u32 = 10;

#[derive(Default)]
pub(super) struct PrPanel {
    /// What GitHub allows here; None until known.
    github: Option<GitHub>,
    /// The branch `pr` was read for.
    branch: Option<String>,
    /// None while it's being read for the first time.
    pr: Option<Result<Option<PullRequest>, String>>,
    loading: bool,
    form: Option<PrForm>,
    /// Merge options, and whether "Fusionner" was clicked once (asks to confirm).
    method: Option<MergeMethod>,
    delete_branch: Option<bool>,
    confirm_merge: bool,
    checks_open: bool,
    /// The hint about `gh` was closed for this session.
    hint_closed: bool,
}

pub(super) struct PrForm {
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    draft: bool,
    generating: bool,
}

impl GitPanel {
    /// Reads the branch's pull request again (and, the first time, what GitHub allows here).
    pub(super) fn refresh_pr(&mut self, cx: &mut Context<Self>) {
        let Some(status) = &self.status else { return };
        let (root, branch) = (status.repo_root.clone(), status.branch.clone());
        if self.pr_panel.loading || !status.has_remote {
            return;
        }
        if self.pr_panel.branch != branch {
            self.pr_panel.pr = None;
            self.pr_panel.form = None;
            self.pr_panel.confirm_merge = false;
        }
        self.pr_panel.branch = branch.clone();
        self.pr_panel.loading = true;
        let known = self.pr_panel.github.clone();
        cx.spawn(async move |this, cx| {
            let read_for = branch.clone();
            let (github, pr) = cx
                .background_executor()
                .spawn(async move {
                    let github = known.unwrap_or_else(|| github::github(&root));
                    let pr = match (&github, &branch) {
                        (GitHub::Ready(repo), Some(branch)) if *branch != repo.default_branch => {
                            Some(github::pull_request(&root, branch))
                        }
                        _ => None,
                    };
                    (github, pr)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let panel = &mut this.pr_panel;
                panel.loading = false;
                if let GitHub::Ready(repo) = &github {
                    panel.method.get_or_insert(repo.merge_methods[0]);
                    panel.delete_branch.get_or_insert(true);
                }
                panel.github = Some(github);
                if panel.branch == read_for {
                    panel.pr = pr;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn pr_panel_branch(&self) -> Option<String> {
        self.pr_panel.branch.clone()
    }

    fn repo(&self) -> Option<&github::Repo> {
        match &self.pr_panel.github {
            Some(GitHub::Ready(repo)) => Some(repo),
            _ => None,
        }
    }

    fn open_pr_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Titre de la pull request"));
        let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 12).placeholder("Description (Markdown)"));
        self.pr_panel.form = Some(PrForm { title, body, draft: false, generating: false });
        cx.notify();
    }

    fn generate_pr_description(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(root), Some(base)) = (self.root(), self.repo().map(|r| r.default_branch.clone())) else { return };
        let Some(form) = &mut self.pr_panel.form else { return };
        if form.generating {
            return;
        }
        form.generating = true;
        self.message = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result =
                cx.background_executor().spawn(async move { git::ai::pull_request_description(&root, &base) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(form) = &mut this.pr_panel.form else { return };
                form.generating = false;
                match result {
                    Ok((title, body)) => {
                        form.title.update(cx, |state, cx| state.set_value(title, window, cx));
                        form.body.update(cx, |state, cx| state.set_value(body, window, cx));
                    }
                    Err(error) => this.message = Some((false, error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn create_pr(&mut self, cx: &mut Context<Self>) {
        let (Some(form), Some(base)) = (&self.pr_panel.form, self.repo().map(|r| r.default_branch.clone())) else {
            return;
        };
        let title = form.title.read(cx).value().to_string();
        let body = form.body.read(cx).value().to_string();
        let draft = form.draft;
        if title.trim().is_empty() {
            self.message = Some((false, "Donne un titre à la pull request".into()));
            cx.notify();
            return;
        }
        self.act_then_pr("Ouverture de la pull request…", cx, move |root| {
            github::create_pull_request(root, &base, &title, &body, draft)
        });
    }

    fn merge_pr(&mut self, number: u64, cx: &mut Context<Self>) {
        let method = self.pr_panel.method.unwrap_or(MergeMethod::Merge);
        let delete = self.pr_panel.delete_branch.unwrap_or(true);
        self.pr_panel.confirm_merge = false;
        self.act_then_pr("Fusion de la pull request…", cx, move |root| {
            github::merge_pull_request(root, number, method, delete)
        });
    }

    /// A git or GitHub action, then the pull request read again (its state changed).
    fn act_then_pr(
        &mut self,
        label: &'static str,
        cx: &mut Context<Self>,
        action: impl FnOnce(&str) -> GitResult<String> + Send + 'static,
    ) {
        let Some(root) = self.root() else { return };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(label);
        self.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { action(&root) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(message) => {
                        this.message = Some((true, message));
                        this.pr_panel.form = None;
                    }
                    Err(error) => this.message = Some((false, error)),
                }
                this.refresh(cx);
                this.refresh_pr(cx);
                cx.emit(GitPanelEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    /// The failed checks' logs, to Claude: fix it, so the CI passes again.
    fn send_failures(&mut self, pr: PullRequest, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some("Lecture des journaux de la CI…");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let text = cx.background_executor().spawn(async move { failures_message(&root, &pr) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                cx.emit(GitPanelEvent::SendToClaude(text));
                cx.notify();
            });
        })
        .detach();
    }

    /// What reviewers wrote, to Claude.
    fn send_comments(&mut self, pr: PullRequest, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some("Lecture des commentaires…");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let number = pr.number;
            let comments = cx.background_executor().spawn(async move { github::comments(&root, number) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match comments {
                    Ok(comments) if comments.is_empty() => {
                        this.message = Some((true, "Aucun commentaire à transmettre".into()));
                    }
                    Ok(comments) => cx.emit(GitPanelEvent::SendToClaude(comments_message(&pr, &comments))),
                    Err(error) => this.message = Some((false, error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_pull_request(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let status = self.status.clone()?;
        let branch = status.branch.clone()?;
        match self.pr_panel.github.clone()? {
            GitHub::Absent => None,
            GitHub::Unavailable(why) => (!self.pr_panel.hint_closed).then(|| self.render_gh_hint(why, cx)),
            GitHub::Ready(repo) if branch == repo.default_branch => None,
            GitHub::Ready(repo) => Some(match self.pr_panel.pr.clone() {
                None => card(theme::line())
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .text_color(theme::faint())
                    .child(Spinner::new().xsmall())
                    .child("Pull request…"),
                Some(Err(error)) => card(theme::line())
                    .text_color(theme::danger_text())
                    .child(div().flex().items_center().gap_1p5().child(icon("git-pull-request")).child(error)),
                Some(Ok(None)) => self.render_no_pr(&repo, &status, cx),
                Some(Ok(Some(pr))) => self.render_pr(pr, &repo, &status, cx),
            }),
        }
    }

    fn render_gh_hint(&mut self, why: String, cx: &mut Context<Self>) -> Div {
        div()
            .mx_2()
            .mt_2()
            .flex()
            .items_start()
            .gap_1p5()
            .px_2()
            .py_1p5()
            .rounded_md()
            .bg(theme::panel_2())
            .text_size(px(11.5))
            .text_color(theme::muted())
            .child(icon("git-pull-request").mt(px(1.)))
            .child(div().flex_1().min_w_0().child(why))
            .child(small_icon_button("gh-hint-close", "close", "Masquer").on_click(cx.listener(|this, _, _, cx| {
                this.pr_panel.hint_closed = true;
                cx.notify();
            })))
    }

    fn render_no_pr(&mut self, repo: &github::Repo, status: &RepoStatus, cx: &mut Context<Self>) -> Div {
        let base = repo.default_branch.clone();
        let Some(form) = &self.pr_panel.form else {
            return div().mx_2().mt_2().child(
                div()
                    .id("pr-open-form")
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::line())
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(theme::fg())
                    .hover(|d| d.bg(theme::panel_2()))
                    .child(icon("git-pull-request-create").text_color(theme::accent()))
                    .child(format!("Créer une pull request vers {base}"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_pr_form(window, cx))),
            );
        };
        let (title, body, draft, generating) = (form.title.clone(), form.body.clone(), form.draft, form.generating);
        let publishes = status.upstream.is_none() || status.ahead > 0;
        let busy = self.busy.is_some();
        card(theme::line())
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_color(theme::fg())
                    .child(icon("git-pull-request-create").text_color(theme::accent()))
                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(format!("Pull request vers {base}")))
                    .child(if generating {
                        Spinner::new().xsmall().color(theme::accent()).into_any_element()
                    } else {
                        small_icon_button("pr-generate", "sparkles", "Écrire le titre et la description avec Claude")
                            .on_click(cx.listener(|this, _, window, cx| this.generate_pr_description(window, cx)))
                            .into_any_element()
                    }),
            )
            .child(Input::new(&title).small())
            .child(
                div()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::line())
                    .bg(theme::bg())
                    .when(generating, |d| d.border_color(theme::accent().opacity(0.5)))
                    .child(Textarea::new(&body).appearance(false).text_size(px(12.5))),
            )
            .child(checkbox("pr-draft", "Brouillon", draft).on_click(cx.listener(|this, _, _, cx| {
                if let Some(form) = &mut this.pr_panel.form {
                    form.draft = !form.draft;
                }
                cx.notify();
            })))
            .when(publishes, |d| {
                d.child(div().text_size(px(11.)).text_color(theme::faint()).child(if status.upstream.is_none() {
                    "La branche sera publiée sur le dépôt distant."
                } else {
                    "Tes commits locaux seront poussés d’abord."
                }))
            })
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        pill("pr-create", "Ouvrir la pull request", true)
                            .when(busy || generating, |d| d.opacity(0.5))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !busy && !generating {
                                    this.create_pr(cx);
                                }
                            })),
                    )
                    .child(pill("pr-cancel", "Annuler", false).on_click(cx.listener(|this, _, _, cx| {
                        this.pr_panel.form = None;
                        cx.notify();
                    }))),
            )
    }

    fn render_pr(&mut self, pr: PullRequest, repo: &github::Repo, status: &RepoStatus, cx: &mut Context<Self>) -> Div {
        let (glyph, color, state) = match pr.state {
            PrState::Open => ("git-pull-request", theme::done(), "Ouverte"),
            PrState::Draft => ("git-pull-request-draft", theme::muted(), "Brouillon"),
            PrState::Merged => ("git-merge", theme::accent(), "Fusionnée"),
            PrState::Closed => ("git-pull-request-closed", theme::danger(), "Fermée"),
        };
        let open = matches!(pr.state, PrState::Open | PrState::Draft);
        let url = pr.url.clone();
        let header = div()
            .id("pr-title")
            .flex()
            .items_start()
            .gap_1p5()
            .cursor_pointer()
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Ouvrir sur GitHub").build(window, cx))
            .on_click(move |_, _, cx| cx.open_url(&url))
            .child(icon(glyph).mt(px(1.)).text_color(color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_color(theme::fg())
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("#{} {}", pr.number, pr.title)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme::faint())
                            .child(format!("{state} · {} → {}", pr.head, pr.base)),
                    ),
            )
            .child(icon("external-link").size(px(12.)).text_color(theme::faint()));
        card(theme::line())
            .gap_2()
            .child(header)
            .when(!pr.checks.is_empty() && pr.state != PrState::Closed, |d| d.child(self.render_checks(&pr, cx)))
            .when(open, |d| {
                d.children(self.render_review(&pr, cx))
                    .when(pr.conflicts, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_color(theme::danger_text())
                                .child(icon("circle-alert").text_color(theme::danger()))
                                .child(format!("Conflits avec {} : merge-la dans ta branche et résous-les.", pr.base)),
                        )
                    })
                    .child(self.render_merge(&pr, repo, cx))
            })
            .when(!open && status.branch.as_deref() == Some(pr.head.as_str()), |d| {
                let base = pr.base.clone();
                d.child(div().flex().child(pill("pr-back-to-base", format!("Revenir sur {base}"), true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        let base = base.clone();
                        this.act_then_pr("Changement de branche…", cx, move |root| git::switch_branch(root, &base))
                    }),
                )))
            })
    }

    fn render_checks(&mut self, pr: &PullRequest, cx: &mut Context<Self>) -> Div {
        let total = pr.checks.len();
        let (failed, pending, passed) =
            (pr.count(CheckState::Failed), pr.count(CheckState::Pending), pr.count(CheckState::Passed));
        let (glyph, color, text) = if failed > 0 {
            ("circle-x", theme::danger(), format!("{failed} échec{} sur {total}", if failed > 1 { "s" } else { "" }))
        } else if pending > 0 {
            ("circle-dot", theme::working(), format!("{pending} en cours sur {total}"))
        } else {
            ("circle-check", theme::done(), format!("{passed} vérification{} réussie{}", s(passed), s(passed)))
        };
        let checks_open = self.pr_panel.checks_open;
        let summary = div()
            .id("pr-checks")
            .flex()
            .items_center()
            .gap_1p5()
            .cursor_pointer()
            .text_color(theme::muted())
            .hover(|d| d.text_color(theme::fg()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.pr_panel.checks_open = !this.pr_panel.checks_open;
                cx.notify();
            }))
            .child(icon(glyph).text_color(color))
            .child(div().flex_1().child(text))
            .child(icons::icon(if checks_open { "chevron-down" } else { "chevron-right" }).size(px(11.)));
        let list = checks_open.then(|| {
            div().flex().flex_col().gap_0p5().pl(px(19.)).children(pr.checks.iter().enumerate().map(|(i, check)| {
                let (glyph, color) = match check.state {
                    CheckState::Passed => ("circle-check", theme::done()),
                    CheckState::Failed => ("circle-x", theme::danger()),
                    CheckState::Pending => ("circle-dot", theme::working()),
                    CheckState::Skipped => ("circle-dot", theme::faint()),
                };
                let url = check.url.clone();
                div()
                    .id(SharedString::from(format!("pr-check-{i}")))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .when(!url.is_empty(), |d| {
                        d.cursor_pointer()
                            .hover(|d| d.text_color(theme::fg()))
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    })
                    .child(icons::icon(glyph).size(px(11.)).text_color(color))
                    .child(div().min_w_0().truncate().child(check.name.clone()))
            }))
        });
        let send = (failed > 0).then(|| {
            let pr = pr.clone();
            div().flex().pl(px(19.)).child(
                pill("pr-send-failures", "Envoyer l’échec à l’agent", true)
                    .child(icons::icon("sparkles").size(px(11.)).text_color(theme::accent()))
                    .on_click(cx.listener(move |this, _, _, cx| this.send_failures(pr.clone(), cx))),
            )
        });
        div().flex().flex_col().gap_1().child(summary).children(list).children(send)
    }

    fn render_review(&mut self, pr: &PullRequest, cx: &mut Context<Self>) -> Option<Div> {
        let decision = match pr.review {
            Review::Approved => Some(("Approuvée", theme::done())),
            Review::ChangesRequested => Some(("Changements demandés", theme::danger_text())),
            Review::Required => Some(("Relecture requise", theme::muted())),
            Review::None => None,
        };
        if decision.is_none() && pr.comments == 0 {
            return None;
        }
        let comments = (pr.comments > 0).then(|| format!("{} commentaire{}", pr.comments, s(pr.comments)));
        let pr_clone = pr.clone();
        let line = div()
            .flex()
            .items_center()
            .gap_1p5()
            .text_color(theme::muted())
            .child(icon("message-square"))
            .when_some(decision, |d, (label, color)| d.child(div().text_color(color).child(label)))
            .when(decision.is_some() && comments.is_some(), |d| d.child("·"))
            .children(comments);
        let send = (pr.comments > 0).then(|| {
            div().flex().pl(px(19.)).child(
                pill("pr-send-comments", "Envoyer les commentaires à l’agent", true)
                    .child(icons::icon("sparkles").size(px(11.)).text_color(theme::accent()))
                    .on_click(cx.listener(move |this, _, _, cx| this.send_comments(pr_clone.clone(), cx))),
            )
        });
        Some(div().flex().flex_col().gap_1().child(line).children(send))
    }

    fn render_merge(&mut self, pr: &PullRequest, repo: &github::Repo, cx: &mut Context<Self>) -> Div {
        let number = pr.number;
        let busy = self.busy.is_some();
        if pr.state == PrState::Draft {
            return div()
                .text_size(px(11.5))
                .text_color(theme::faint())
                .child("Brouillon : passe-la en « prête pour relecture » sur GitHub pour pouvoir la fusionner.");
        }
        let method = self.pr_panel.method.unwrap_or(repo.merge_methods[0]);
        let delete = self.pr_panel.delete_branch.unwrap_or(true);
        let methods = repo.merge_methods.clone();
        let failing = pr.count(CheckState::Failed) + pr.count(CheckState::Pending);
        let confirm = self.pr_panel.confirm_merge;
        let conflicts = pr.conflicts;
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .pt_1()
            .border_t_1()
            .border_color(theme::line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        pill("pr-method", method.label(), false)
                            .border_1()
                            .border_color(theme::line())
                            .when(methods.len() > 1, |d| d.child(icons::icon("chevrons-up-down").size(px(10.))))
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new("Façon de fusionner (clic : changer)")
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let at = methods.iter().position(|m| *m == method).unwrap_or(0);
                                this.pr_panel.method = Some(methods[(at + 1) % methods.len()]);
                                this.pr_panel.confirm_merge = false;
                                cx.notify();
                            })),
                    )
                    .child(checkbox("pr-delete-branch", "Supprimer la branche", delete).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.pr_panel.delete_branch = Some(!delete);
                            cx.notify();
                        },
                    ))),
            )
            .when(confirm && failing > 0, |d| {
                d.child(div().text_size(px(11.5)).text_color(theme::warning()).child(format!(
                    "{failing} vérification{} pas encore réussie{}.",
                    s(failing),
                    s(failing)
                )))
            })
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        div()
                            .id("pr-merge")
                            .flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .py_1()
                            .rounded_md()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .bg(theme::accent())
                            .text_color(theme::bg())
                            .when(busy || pr.conflicts, |d| d.opacity(0.4))
                            .when(!busy && !pr.conflicts, |d| d.cursor_pointer().hover(|d| d.bg(theme::accent_hover())))
                            .child(icons::icon("git-merge").size(px(12.)).text_color(theme::bg()))
                            .child(if confirm {
                                format!("Confirmer : fusionner dans {}", pr.base)
                            } else {
                                format!("Fusionner dans {}", pr.base)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if busy || conflicts {
                                    return;
                                }
                                if this.pr_panel.confirm_merge {
                                    this.merge_pr(number, cx);
                                } else {
                                    this.pr_panel.confirm_merge = true;
                                    cx.notify();
                                }
                            })),
                    )
                    .when(confirm, |d| {
                        d.child(pill("pr-merge-cancel", "Annuler", false).on_click(cx.listener(|this, _, _, cx| {
                            this.pr_panel.confirm_merge = false;
                            cx.notify();
                        })))
                    }),
            )
    }
}

fn s(n: usize) -> &'static str {
    if n > 1 { "s" } else { "" }
}

fn icon(name: &'static str) -> Svg {
    icons::icon(name).size(px(13.))
}

fn card(border: Hsla) -> Div {
    div()
        .mx_2()
        .mt_2()
        .flex()
        .flex_col()
        .rounded_md()
        .border_1()
        .border_color(border)
        .px_2p5()
        .py_2()
        .text_size(px(12.))
}

fn checkbox(id: &'static str, label: &'static str, checked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(theme::muted())
        .child(
            div()
                .size(px(12.))
                .rounded_sm()
                .border_1()
                .border_color(theme::faint())
                .when(checked, |d| d.bg(theme::accent()).border_color(theme::accent())),
        )
        .child(label)
}

/// The message to Claude for failed checks: each one's log, or its link when it can't be read.
fn failures_message(root: &str, pr: &PullRequest) -> String {
    let mut text = format!(
        "La CI de la pull request #{} (« {} ») échoue. Trouve la cause et corrige-la, puis commite et pousse pour que la CI repasse.\n",
        pr.number, pr.title
    );
    for check in pr.checks.iter().filter(|c| c.state == CheckState::Failed) {
        text.push_str(&format!("\n### {}\n", check.name));
        match github::failed_log(root, check) {
            Ok(log) if !log.trim().is_empty() => text.push_str(&format!("```\n{}\n```\n", log.trim())),
            Ok(_) => text.push_str(&format!("(journal vide) {}\n", check.url)),
            Err(error) => text.push_str(&format!("Journal illisible ({error}) : {}\n", check.url)),
        }
    }
    text
}

/// The message to Claude for reviewers' comments.
fn comments_message(pr: &PullRequest, comments: &[github::Comment]) -> String {
    let mut text = format!(
        "Voici les commentaires de relecture de la pull request #{} (« {} »). Prends-les en compte, puis commite et pousse :\n",
        pr.number, pr.title
    );
    for comment in comments {
        let body = comment.body.replace('\n', "\n  ");
        match &comment.place {
            Some(place) => text.push_str(&format!("\n- **{}** sur `{place}` : {body}", comment.author)),
            None => text.push_str(&format!("\n- **{}** : {body}", comment.author)),
        }
    }
    text
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's own `test` macro would shadow Rust's.
    use super::comments_message;
    use git::github::{self, PrState, PullRequest, Review};

    #[test]
    fn comments_become_one_message() {
        let pr = PullRequest {
            number: 3,
            title: "Ajoute X".into(),
            url: String::new(),
            state: PrState::Open,
            base: "main".into(),
            head: "feat/x".into(),
            checks: Vec::new(),
            review: Review::ChangesRequested,
            conflicts: false,
            comments: 2,
        };
        let text = comments_message(
            &pr,
            &[
                github::Comment { author: "bob".into(), place: Some("src/a.rs:4".into()), body: "Pas ici".into() },
                github::Comment { author: "ana".into(), place: None, body: "Bien\nvu".into() },
            ],
        );
        assert!(text.starts_with("Voici les commentaires de relecture de la pull request #3"));
        assert!(text.contains("- **bob** sur `src/a.rs:4` : Pas ici"));
        assert!(text.contains("- **ana** : Bien\n  vu"));
    }
}
