//! The composer: the message field, its `/` and `@` suggestions, and the model, mode and
//! effort pickers.

use super::*;

impl ChatView {
    /// Completions for what's being typed: `/commands` while it's the only word, `@files` and the
    /// rich mentions (`@diff`, `@commit:`…) at the end.
    pub(crate) fn suggestions(&mut self, cx: &mut Context<Self>) -> Vec<(String, String, String)> {
        let text = self.composer.read(cx).value().to_string();
        if self.suggestions_closed.as_ref() == Some(&text) {
            return Vec::new();
        }
        if let Some(query) = text.strip_prefix('/').filter(|q| !q.contains(char::is_whitespace)) {
            let query = query.to_lowercase();
            let mut matches: Vec<(String, String, String)> = self
                .commands
                .iter()
                .filter(|c| c.name.to_lowercase().contains(&query) || c.description.to_lowercase().contains(&query))
                .map(|c| (format!("/{}", c.name), c.description.clone(), format!("/{} ", c.name)))
                .collect();
            matches.sort_by_key(|(name, _, _)| !name[1..].to_lowercase().starts_with(&query));
            matches.truncate(8);
            return matches;
        }
        let last = text.rsplit(char::is_whitespace).next().unwrap_or_default();
        if let Some(query) = last.strip_prefix('@') {
            let prefix = &text[..text.len() - last.len()];
            if let Some(list) = self.mention_suggestions(query, prefix, cx) {
                return list;
            }
            let query = query.to_lowercase();
            let mut out: Vec<(String, String, String)> = mentions::KINDS
                .iter()
                .filter(|(kind, _)| kind[1..].starts_with(&query))
                .map(|(kind, description)| {
                    let space = if kind.ends_with(':') { "" } else { " " };
                    (kind.to_string(), description.to_string(), format!("{prefix}{kind}{space}"))
                })
                .collect();
            let room = 10usize.saturating_sub(out.len()).max(3);
            let files = self.project_files.get_or_insert_with(|| list_files(&self.cwd));
            let mut scored: Vec<(usize, &String)> =
                files.iter().filter_map(|f| fuzzy_score(&f.to_lowercase(), &query).map(|s| (s, f))).collect();
            scored.sort_by_key(|(s, f)| (*s, f.len()));
            out.extend(
                scored
                    .into_iter()
                    .take(room)
                    .map(|(_, f)| (f.clone(), String::new(), format!("{prefix}@{} ", quote_mention(f)))),
            );
            return out;
        }
        Vec::new()
    }

    /// After `@commit:`, `@diff:`, `@terminal:` or `@issue:`: what can follow. None for anything else.
    fn mention_suggestions(
        &mut self,
        query: &str,
        prefix: &str,
        cx: &mut Context<Self>,
    ) -> Option<Vec<(String, String, String)>> {
        let (kind, arg) = query.split_once([':', '#'])?;
        let arg = arg.to_lowercase();
        let entry = |token: String, description: String| {
            let replacement = format!("{prefix}{token} ");
            (token, description, replacement)
        };
        let list: Vec<(String, String, String)> = match kind {
            "commit" => {
                let cwd = self.cwd.clone();
                self.mention_lists
                    .commits
                    .get_or_insert_with(|| recent_commits(&cwd))
                    .iter()
                    .filter(|(sha, subject)| sha.starts_with(&arg) || subject.to_lowercase().contains(&arg))
                    .map(|(sha, subject)| entry(format!("@commit:{sha}"), subject.clone()))
                    .collect()
            }
            "diff" => {
                let cwd = self.cwd.clone();
                self.mention_lists
                    .branches
                    .get_or_insert_with(|| branches(&cwd))
                    .iter()
                    .filter(|b| b.to_lowercase().contains(&arg))
                    .map(|b| entry(format!("@diff:{b}"), format!("Ce qui a changé depuis {b}")))
                    .collect()
            }
            "terminal" => {
                let terminals = self.terminals.as_ref().map(|t| t.list(cx)).unwrap_or_default();
                terminals
                    .into_iter()
                    .filter(|(n, label)| n.to_string().starts_with(&arg) || label.to_lowercase().contains(&arg))
                    .map(|(n, label)| entry(format!("@terminal:{n}"), label))
                    .collect()
            }
            "issue" => {
                let arg = arg.trim_start_matches('#');
                self.load_issues(cx);
                match &self.mention_lists.issues {
                    Some(Ok(issues)) => issues
                        .iter()
                        .filter(|(n, title)| n.to_string().starts_with(arg) || title.to_lowercase().contains(arg))
                        .map(|(n, title)| entry(format!("@issue:{n}"), title.clone()))
                        .collect(),
                    _ => Vec::new(),
                }
            }
            _ => return None,
        };
        Some(list.into_iter().take(10).collect())
    }

    /// The open issues, read once in the background for the `@issue:` completions.
    fn load_issues(&mut self, cx: &mut Context<Self>) {
        if self.mention_lists.issues.is_some() || self.mention_lists.issues_loading {
            return;
        }
        self.mention_lists.issues_loading = true;
        let cwd = self.cwd.clone();
        let task = cx.spawn(async move |this, cx| {
            let issues = cx.background_executor().spawn(async move { git::github::open_issues(&cwd) }).await;
            let _ = this.update(cx, |this, cx| {
                this.mention_lists.issues = Some(issues);
                this.mention_lists.issues_loading = false;
                cx.notify();
            });
        });
        self._tasks.push(task);
    }

    /// ↑ ↓ move through the open suggestions, Tab takes the chosen one, Échap closes them. Other
    /// keys, and these when no suggestion is open, go on to the message field.
    pub(crate) fn suggestion_key(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let key = keystroke.key.as_str();
        if keystroke.modifiers.modified() || !matches!(key, "up" | "down" | "tab" | "escape") {
            return;
        }
        if !self.composer.read(cx).focus_handle(cx).is_focused(window) {
            return;
        }
        let count = self.suggestions(cx).len();
        if count == 0 {
            return;
        }
        match key {
            "up" => self.suggestion = self.suggestion.min(count - 1).checked_sub(1).unwrap_or(count - 1),
            "down" => self.suggestion = (self.suggestion.min(count - 1) + 1) % count,
            "tab" => {
                self.accept_suggestion(window, cx);
            }
            _ => self.suggestions_closed = Some(self.composer.read(cx).value().to_string()),
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn accept_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let suggestions = self.suggestions(cx);
        let Some((label, _, replacement)) =
            suggestions.get(self.suggestion.min(suggestions.len().saturating_sub(1))).cloned()
        else {
            return false;
        };
        let text = self.composer.read(cx).value().to_string();
        // Already written out (a full command, a mention) and Enter pressed: send it rather than
        // completing it again.
        if text.trim() == label || text.trim_end() == replacement.trim_end() {
            return false;
        }
        self.composer.update(cx, |state, cx| state.set_value(replacement, window, cx));
        self.suggestion = 0;
        cx.notify();
        true
    }

    pub(crate) fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let suggestions = self.suggestions(cx);
        let selected = self.suggestion.min(suggestions.len().saturating_sub(1));
        let working = self.status == Status::Working;
        let blocked = !self.permissions.is_empty();
        let name = self.agent_name();
        let placeholder: SharedString = if blocked {
            format!("Réponds à {name} ci-dessus, ou écris un message…").into()
        } else if working {
            format!("{name} travaille — ton message sera lu ensuite (Échap pour interrompre)").into()
        } else {
            format!("Écris à {name}…  ( / pour les commandes, @ pour un fichier, @diff, @issue… )").into()
        };
        if self.composer_placeholder != placeholder {
            self.composer_placeholder = placeholder.clone();
            self.composer.update(cx, |state, cx| state.set_placeholder(placeholder, window, cx));
        }

        let popup = (!suggestions.is_empty()).then(|| {
            div()
                .absolute()
                .bottom_full()
                .left_0()
                .right_0()
                .mb_1()
                .rounded(px(10.))
                .border_1()
                .border_color(theme::line_strong())
                .bg(theme::surface())
                .py_1()
                .shadow_lg()
                .children(suggestions.iter().enumerate().map(|(i, (label, description, replacement))| {
                    let replacement = replacement.clone();
                    div()
                        .id(SharedString::from(format!("suggestion-{i}")))
                        .flex()
                        .gap_3()
                        .px_3()
                        .py_1()
                        .cursor_pointer()
                        .text_size(px(13.))
                        .when(i == selected, |d| d.bg(theme::line()))
                        .hover(|d| d.bg(theme::line()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.composer.update(cx, |state, cx| state.set_value(replacement.clone(), window, cx));
                            this.focus(window, cx);
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(ui::theme::mono_family())
                                .text_color(theme::accent())
                                .child(label.clone()),
                        )
                        .child(div().min_w_0().truncate().text_color(theme::muted()).child(description.clone()))
                }))
        });

        let models: Vec<(String, String)> = if self.models.is_empty() {
            vec![
                ("default".into(), "Par défaut".into()),
                ("opus".into(), "Opus".into()),
                ("sonnet".into(), "Sonnet".into()),
                ("haiku".into(), "Haiku".into()),
            ]
        } else {
            self.models.iter().map(|m| (m.value.clone(), m.display_name.clone())).collect()
        };
        let model_value = self.model.clone().unwrap_or_else(|| "default".into());
        let model_label =
            models.iter().find(|(v, _)| *v == model_value).map(|(_, l)| l.clone()).unwrap_or(model_value.clone());
        let efforts: Vec<String> =
            self.models.iter().find(|m| m.value == model_value).map(|m| m.effort_levels.clone()).unwrap_or_default();
        let context = match (self.context_tokens, self.context_window) {
            (Some(t), Some(w)) if w > 0 => Some(format!("{} % du contexte", (t * 100 / w).min(100))),
            (Some(t), _) => Some(format!("{}k tokens", (t + 500) / 1000)),
            _ => None,
        };
        let mode = self.permission_mode.clone();
        let effort = self.effort.clone();
        let entity = cx.entity();
        let claude_options = self.caps.claude_options;
        // The other agents offer their own choices (mode, model…), drawn the same way.
        let choices: Vec<crate::acp_chat::AcpChoice> =
            if claude_options { Vec::new() } else { self.acp_choices().to_vec() };

        let toolbar = div()
            .flex()
            .items_center()
            .gap_1()
            .px(px(10.))
            .pb(px(10.))
            .child(
                div()
                    .id("attach-image")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(22.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(theme::faint())
                    .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Joindre une image (ou colle-la directement)")
                            .build(window, cx)
                    })
                    .child(icons::icon("image").size(px(14.)))
                    .on_click(cx.listener(|this, _, window, cx| this.pick_images(window, cx))),
            )
            .children(choices.into_iter().map(|choice| {
                let e = entity.clone();
                let current = choice.current.clone();
                let id = choice.id.clone();
                Button::new(SharedString::from(format!("acp-choice-{}", choice.id)))
                    .ghost()
                    .xsmall()
                    .label(choice.current_name())
                    .tooltip(choice.label.clone())
                    .dropdown_menu(move |mut menu, _, _| {
                        for (value, name) in &choice.values {
                            let (e, id, value) = (e.clone(), id.clone(), value.clone());
                            let checked = value == current;
                            menu = menu.item(PopupMenuItem::new(name.clone()).checked(checked).on_click(
                                move |_, _, cx| {
                                    e.update(cx, |this, cx| this.set_acp_choice(id.clone(), value.clone(), cx));
                                },
                            ));
                        }
                        menu
                    })
            }))
            .when(claude_options, |d| {
                d.child({
                    let e = entity.clone();
                    Button::new("model").ghost().xsmall().label(model_label).dropdown_menu(move |mut menu, _, _| {
                        for (value, label) in &models {
                            let (e, value) = (e.clone(), value.clone());
                            let checked = value == model_value;
                            menu = menu.item(PopupMenuItem::new(label.clone()).checked(checked).on_click(
                                move |_, _, cx| {
                                    e.update(cx, |this, cx| {
                                        this.set_model((value != "default").then(|| value.clone()), cx)
                                    });
                                },
                            ));
                        }
                        menu
                    })
                })
            })
            .when(claude_options, |d| {
                d.child({
                    let e = entity.clone();
                    let current = mode.clone();
                    Button::new("mode").ghost().xsmall().label(mode_label(&mode)).dropdown_menu(
                        move |mut menu, _, _| {
                            for (value, label, _) in PERMISSION_MODES {
                                let e = e.clone();
                                menu = menu.item(PopupMenuItem::new(label).checked(current == value).on_click(
                                    move |_, _, cx| {
                                        e.update(cx, |this, cx| {
                                            if value == "bypassPermissions" {
                                                // Asked each time: "Tout autoriser" lets Claude run anything without a word.
                                                this.confirming_bypass = true;
                                                cx.notify();
                                            } else {
                                                this.set_permission_mode(value, cx);
                                            }
                                        });
                                    },
                                ));
                            }
                            menu
                        },
                    )
                })
            })
            .when(claude_options && !efforts.is_empty(), |d| {
                let e = entity.clone();
                let current = effort.clone();
                d.child(
                    Button::new("effort")
                        .ghost()
                        .xsmall()
                        .label(format!("Effort : {}", effort.clone().unwrap_or_else(|| "auto".into())))
                        .dropdown_menu(move |mut menu, _, _| {
                            for level in &efforts {
                                let (e, level) = (e.clone(), level.clone());
                                menu = menu.item(
                                    PopupMenuItem::new(level.clone())
                                        .checked(current.as_deref() == Some(level.as_str()))
                                        .on_click(move |_, _, cx| {
                                            e.update(cx, |this, cx| this.set_effort(Some(level.clone()), cx));
                                        }),
                                );
                            }
                            menu
                        }),
                )
            })
            .child(div().flex_1())
            .when_some(context, |d, c| d.child(div().text_size(px(11.)).text_color(theme::faint()).child(c)))
            .when_some(self.cost_usd.filter(|c| *c > 0.), |d, c| {
                d.child(div().text_size(px(11.)).text_color(theme::faint()).child(format!("· {c:.2} $")))
            })
            .child(if working {
                button("interrupt", "Arrêter", ButtonTone::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.interrupt(cx)))
                    .into_any_element()
            } else {
                button("send", "Envoyer", ButtonTone::Primary)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                    .into_any_element()
            });

        div().relative().flex_shrink_0().px_6().pb_4().pt_1().child(
            div().relative().max_w(px(920.)).w_full().mx_auto().children(popup).child(
                div()
                    .rounded(px(14.))
                    .border_1()
                    .border_color(if blocked { theme::tint(theme::waiting(), 0.45) } else { theme::line_strong() })
                    .bg(theme::surface())
                    .when(!self.attachments.is_empty(), |d| d.child(self.render_attachments(cx)))
                    .child(div().px(px(6.)).pt(px(6.)).child(
                        Textarea::new(&self.composer).appearance(false).text_size(px(14.5)).on_paste({
                            let chat = cx.entity().downgrade();
                            move |item, _, cx| chat.update(cx, |this, cx| this.paste_images(item, cx)).unwrap_or(false)
                        }),
                    ))
                    .child(toolbar),
            ),
        )
    }
}

/// What the `@commit:`, `@diff:` and `@issue:` completions list, read once per message.
#[derive(Default)]
pub(crate) struct MentionLists {
    /// (short hash, subject), the most recent first.
    commits: Option<Vec<(String, String)>>,
    branches: Option<Vec<String>>,
    issues: Option<Result<Vec<(u64, String)>, String>>,
    issues_loading: bool,
}

fn recent_commits(cwd: &str) -> Vec<(String, String)> {
    git::git(cwd, &["log", "-40", "--format=%h%x09%s"])
        .map(|out| {
            out.lines()
                .filter_map(|l| l.split_once('\t'))
                .map(|(sha, subject)| (sha.to_string(), subject.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// Local branches, then remote ones.
fn branches(cwd: &str) -> Vec<String> {
    git::git(cwd, &["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes"])
        .map(|out| {
            out.lines()
                .filter(|r| !r.ends_with("/HEAD"))
                .filter_map(|r| r.strip_prefix("refs/heads/").or(r.strip_prefix("refs/remotes/")))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// The project's files for `@` mentions: tracked and untracked, minus what git ignores.
pub(crate) fn list_files(cwd: &str) -> Vec<String> {
    git::git(cwd, &["ls-files", "--cached", "--others", "--exclude-standard"])
        .map(|out| out.lines().map(String::from).take(50_000).collect())
        .unwrap_or_default()
}

/// Lower is better; None when `query` isn't a subsequence of `path`.
pub(crate) fn fuzzy_score(path: &str, query: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(path.matches('/').count() * 100 + path.len());
    }
    if let Some(at) = path.rfind(query) {
        let in_name = path[at..].find('/').is_none();
        return Some(if in_name { 0 } else { 50 } + at);
    }
    let mut chars = path.char_indices();
    let mut first = None;
    let mut last = 0;
    for q in query.chars() {
        let (i, _) = chars.find(|(_, c)| *c == q)?;
        first.get_or_insert(i);
        last = i;
    }
    Some(1000 + last - first.unwrap_or(0))
}

pub(crate) fn quote_mention(path: &str) -> String {
    if path.contains(char::is_whitespace) { format!("\"{path}\"") } else { path.to_string() }
}
