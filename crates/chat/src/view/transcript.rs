//! The conversation: messages, answers in Markdown (with their links), thinking, tool calls
//! folded into groups, diffs and todos.

use super::*;

impl ChatView {
    pub(crate) fn render_block(&mut self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(block) = self.blocks.get(ix).cloned() else { return div().into_any_element() };
        let working = self.status == Status::Working;
        let last = ix + 1 == self.blocks.len();
        let marker = self.marker(&block);
        let content = match block {
            Block::Row(i) => self.render_row(i, working, cx),
            Block::Aside(i) => self.render_aside(i, cx),
            Block::Group { id, items } => self.render_group(&id, &items, working && last, cx),
            Block::Steps { id, items, turn, open } => self.render_steps(&id, &items, turn, open, cx),
        };
        // Centered like the composer, whatever the pane's width; Claude's side hangs on a rail.
        let inner = match marker {
            None => div().w_full().py(px(8.)).child(content),
            Some(marker) => div()
                .relative()
                .flex()
                .w_full()
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .w(px(26.))
                        .child(div().absolute().left(px(5.)).top_0().bottom_0().w(px(1.)).bg(theme::line_strong()))
                        .when_some(marker, |d, (square, color)| {
                            d.child(
                                div()
                                    .absolute()
                                    .left(px(1.))
                                    .top(px(13.))
                                    .size(px(9.))
                                    .rounded(if square { px(3.) } else { px(5.) })
                                    .bg(theme::bg())
                                    .border(px(1.5))
                                    .border_color(color),
                            )
                        }),
                )
                .child(div().flex_1().min_w_0().py(px(6.)).child(content)),
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(div().w_full().max_w(px(920.)).px_6().child(inner))
            .into_any_element()
    }

    /// Where a block sits: None off the rail (the user's messages); on the rail, Some(None) without
    /// a mark, or the mark's shape (square for actions) and color.
    fn marker(&self, block: &Block) -> Option<Option<(bool, Hsla)>> {
        let index = match block {
            Block::Group { .. } => return Some(Some((true, theme::working()))),
            Block::Steps { .. } => return Some(Some((true, theme::faint()))),
            Block::Row(i) | Block::Aside(i) => *i,
        };
        match &self.fold.items[index].kind {
            ItemKind::User { .. } => None,
            ItemKind::Command { name, .. } if name == "clear" => None,
            ItemKind::Command { .. } => None,
            ItemKind::Turn { outcome: Outcome::Error, .. } => Some(Some((false, theme::danger()))),
            ItemKind::Turn { .. } => Some(None),
            ItemKind::Tool { name, .. }
                if file_edits(name, &Map::new()).is_some()
                    || matches!(name.as_str(), "Edit" | "MultiEdit" | "Write" | "NotebookEdit") =>
            {
                Some(Some((true, theme::accent())))
            }
            ItemKind::Tool { .. } => Some(Some((true, theme::working()))),
            ItemKind::Notice { tone: Tone::Error, .. } => Some(Some((false, theme::danger()))),
            ItemKind::Notice { tone: Tone::Warning, .. } => Some(Some((false, theme::warning()))),
            _ => Some(Some((false, theme::faint()))),
        }
    }

    /// Claude's text on the way to its answer: the same words, quieter.
    fn render_aside(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        div().text_size(px(13.5)).text_color(theme::muted()).child(self.message_view(index, cx)).into_any_element()
    }

    /// A finished turn's work, on one line: how long, what it did; a click shows it all.
    fn render_steps(
        &mut self,
        id: &str,
        items: &[usize],
        turn: Option<usize>,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows: Vec<&ChatItem> = items.iter().map(|i| &self.fold.items[*i]).collect();
        let tools: Vec<&str> = rows
            .iter()
            .filter_map(|r| match &r.kind {
                ItemKind::Tool { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        let failed = rows
            .iter()
            .filter(|r| matches!(&r.kind, ItemKind::Tool { result: Some(result), .. } if result.is_error))
            .count();
        let texts =
            rows.iter().filter(|r| matches!(&r.kind, ItemKind::Text { text, .. } if !text.trim().is_empty())).count();
        let duration = turn.and_then(|t| match &self.fold.items[t].kind {
            ItemKind::Turn { duration_ms: Some(ms), .. } => Some(tools::format_duration(*ms)),
            _ => None,
        });
        let title = match duration {
            Some(duration) => format!("Travail · {duration}"),
            None => "Travail".to_string(),
        };
        let mut detail = vec![format!("{} action{}", tools.len(), if tools.len() > 1 { "s" } else { "" })];
        if texts > 0 {
            detail.push(format!("{texts} message{}", if texts > 1 { "s" } else { "" }));
        }
        let summary = tools::summarize_tools(tools.iter().copied());
        let steps_id = id.to_string();
        div()
            .id(SharedString::from(format!("{id}:header")))
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .min_w_0()
            .px_1()
            .py(px(2.))
            .rounded_md()
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(theme::muted())
            .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.open_steps.remove(&steps_id) {
                    this.open_steps.insert(steps_id.clone());
                }
                this.flush(cx);
            }))
            .child(
                icons::icon(if open { "chevron-down" } else { "chevron-right" })
                    .size(px(12.))
                    .text_color(theme::faint()),
            )
            .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).child(title))
            .child(div().flex_shrink_0().text_color(theme::faint()).child(detail.join(", ")))
            .child(div().min_w_0().truncate().text_color(theme::faint()).child(format!("· {summary}")))
            .when(failed > 0, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_color(theme::danger())
                        .child(format!("· {failed} erreur{}", if failed > 1 { "s" } else { "" })),
                )
            })
            .into_any_element()
    }

    pub(crate) fn render_group(&mut self, id: &str, items: &[usize], live: bool, cx: &mut Context<Self>) -> AnyElement {
        let open = self.open_groups.contains(id);
        let rows: Vec<&ChatItem> = items.iter().map(|i| &self.fold.items[*i]).collect();
        let tool_rows: Vec<(&String, &Map<String, Value>, bool, bool)> = rows
            .iter()
            .filter_map(|r| match &r.kind {
                ItemKind::Tool { name, input, result, .. } => {
                    Some((name, input, result.is_none(), result.as_ref().is_some_and(|r| r.is_error)))
                }
                _ => None,
            })
            .collect();
        let failed = tool_rows.iter().filter(|t| t.3).count();
        let pending = if live { tool_rows.iter().rev().find(|t| t.2) } else { None };
        let thinking = live && matches!(rows.last().map(|r| &r.kind), Some(ItemKind::Thinking { streaming: true, .. }));
        let count = tool_rows.len();
        let summary = tools::summarize_tools(tool_rows.iter().map(|t| t.0.as_str()));
        let group_id = id.to_string();

        let header = div()
            .id(SharedString::from(format!("{id}:header")))
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .min_w_0()
            .px_1()
            .py(px(2.))
            .rounded_md()
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(theme::muted())
            .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.open_groups.remove(&group_id) {
                    this.open_groups.insert(group_id.clone());
                }
                this.list_changed(cx);
            }))
            .child(
                icons::icon(if open { "chevron-down" } else { "chevron-right" })
                    .size(px(12.))
                    .text_color(theme::faint()),
            )
            .map(|d| match (pending, thinking) {
                (Some((name, input, _, _)), _) => {
                    let display = tools::display(name, input, &self.cwd);
                    d.child(Spinner::new().xsmall().color(theme::working()))
                        .child(div().flex_shrink_0().text_color(theme::fg()).child(display.title))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(ui::theme::mono_family())
                                .text_size(px(12.))
                                .text_color(theme::faint())
                                .child(display.detail),
                        )
                        .child(
                            div()
                                .ml_auto()
                                .flex_shrink_0()
                                .pl_2()
                                .text_size(px(11.))
                                .text_color(theme::faint())
                                .child(format!("{count} actions")),
                        )
                }
                (None, true) => d.child(div().text_color(theme::faint()).child("Réflexion…")).child(
                    div()
                        .ml_auto()
                        .flex_shrink_0()
                        .pl_2()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(format!("{count} actions")),
                ),
                _ => d.child(div().flex_shrink_0().text_color(theme::fg()).child(format!("{count} actions"))).child(
                    div().min_w_0().truncate().child(summary.clone()).when(failed > 0, |d| {
                        d.child(
                            div()
                                .text_color(theme::danger())
                                .child(format!(" · {failed} erreur{}", if failed > 1 { "s" } else { "" })),
                        )
                    }),
                ),
            });
        let body = open.then(|| {
            let children: Vec<AnyElement> = items.iter().map(|i| self.render_row(*i, live, cx)).collect();
            div()
                .mt_1()
                .ml(px(9.))
                .pl_3()
                .border_l_1()
                .border_color(theme::line())
                .flex()
                .flex_col()
                .gap_1()
                .children(children)
        });
        div().flex().flex_col().child(header).children(body).into_any_element()
    }

    pub(crate) fn render_row(&mut self, index: usize, working: bool, cx: &mut Context<Self>) -> AnyElement {
        let item = self.fold.items[index].clone();
        match &item.kind {
            ItemKind::User { text, images, state, uuid } => {
                let queued = *state == UserState::Queued;
                let cancelled = *state == UserState::Cancelled;
                // "Revenir ici", on hover, for the messages the conversation can go back to.
                let rewind = uuid
                    .clone()
                    .filter(|_| self.caps.rewind && !matches!(self.status, Status::Working | Status::Starting))
                    .filter(|uuid| self.digest(cx).checkpoints.iter().any(|c| &c.uuid == uuid))
                    .map(|uuid| {
                        div()
                            .id(SharedString::from(format!("rewind-{uuid}")))
                            .invisible()
                            .group_hover("user-message", |d| d.visible())
                            .px(px(8.))
                            .py(px(1.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(theme::muted())
                            .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "Ramène la conversation et les fichiers juste avant ce message",
                                )
                                .build(window, cx)
                            })
                            .child("Revenir ici")
                            .on_click(cx.listener(move |this, _, _, cx| this.rewind_to(&uuid, cx)))
                    });
                div()
                    .flex()
                    .child(
                        div()
                            .group("user-message")
                            .flex()
                            .flex_col()
                            .gap_1()
                            .w_full()
                            .rounded(px(12.))
                            .bg(theme::raised())
                            .px(px(14.))
                            .py(px(12.))
                            .text_size(px(14.5))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .h(px(16.))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::accent())
                                            .child("TOI"),
                                    )
                                    .children(rewind),
                            )
                            .when(cancelled, |d| d.opacity(0.5).line_through())
                            .when(!images.is_empty(), |d| d.child(self.render_images(&item.id, images, cx)))
                            .when(!text.is_empty(), |d| d.child(self.message_view(index, cx)))
                            .when(queued, |d| {
                                d.child(
                                    div()
                                        .mt_1()
                                        .text_size(px(11.))
                                        .text_color(theme::faint())
                                        .child(format!("En attente — {} le lira ensuite", self.agent_name())),
                                )
                            })
                            .when(cancelled, |d| {
                                d.child(div().mt_1().text_size(px(11.)).text_color(theme::faint()).child("Annulé"))
                            }),
                    )
                    .into_any_element()
            }
            ItemKind::Text { .. } => div().text_size(px(14.5)).child(self.message_view(index, cx)).into_any_element(),
            ItemKind::Thinking { text, streaming } => {
                if text.trim().is_empty() && !streaming {
                    return div().into_any_element();
                }
                let id = item.id.clone();
                let open = self.open_tools.contains(&id);
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(SharedString::from(format!("{id}:toggle")))
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(theme::faint())
                            .hover(|d| d.text_color(theme::muted()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.open_tools.remove(&id) {
                                    this.open_tools.insert(id.clone());
                                }
                                this.list_changed(cx);
                            }))
                            .child(icons::icon(if open { "chevron-down" } else { "chevron-right" }).size(px(11.)))
                            .child(if *streaming { "Réflexion…" } else { "Réflexion" }),
                    )
                    .when(open, |d| {
                        d.child(div().mt_1().pl_4().text_size(px(13.)).text_color(theme::muted()).child(text.clone()))
                    })
                    .into_any_element()
            }
            ItemKind::Tool { .. } => self.render_tool(&item, working, cx),
            ItemKind::Command { name, args, output } => {
                if name == "clear" {
                    return div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .py_2()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(div().flex_1().h(px(1.)).bg(theme::line()))
                        .child("Nouvelle conversation")
                        .child(div().flex_1().h(px(1.)).bg(theme::line()))
                        .into_any_element();
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div().flex().justify_end().child(
                            div()
                                .rounded_md()
                                .bg(theme::panel_2())
                                .px_2()
                                .py(px(2.))
                                .font_family(ui::theme::mono_family())
                                .text_size(px(12.))
                                .text_color(theme::accent())
                                .child(format!("/{name} {args}")),
                        ),
                    )
                    .when_some(output.clone(), |d, out| {
                        d.child(if crate::fold::looks_like_markdown(&out) {
                            div()
                                .text_size(px(13.))
                                .child(markdown(SharedString::from(format!("{}:out", item.id)), &out))
                                .into_any_element()
                        } else {
                            pre(out, false).into_any_element()
                        })
                    })
                    .into_any_element()
            }
            ItemKind::Notice { tone, text, markdown: md, terminal_action } => {
                let color = match tone {
                    Tone::Info => theme::muted(),
                    Tone::Warning => theme::warning(),
                    Tone::Error => theme::danger_text(),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .rounded_md()
                    .when(*tone == Tone::Error, |d| {
                        d.border_1()
                            .border_color(theme::danger().opacity(0.3))
                            .bg(theme::danger().opacity(0.05))
                            .px_3()
                            .py_2()
                    })
                    .text_size(px(13.))
                    .text_color(color)
                    .child(if *md {
                        markdown(SharedString::from(item.id.clone()), text).into_any_element()
                    } else {
                        div().child(text.clone()).into_any_element()
                    })
                    .when(*terminal_action, |d| {
                        d.child(
                            div().child(
                                button(
                                    SharedString::from(format!("{}:terminal", item.id)),
                                    "Ouvrir dans un terminal",
                                    ButtonTone::Secondary,
                                )
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(ChatViewEvent::OpenInTerminal))),
                            ),
                        )
                    })
                    .into_any_element()
            }
            ItemKind::Turn { duration_ms, outcome, error, .. } => match outcome {
                Outcome::Error => div()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::danger().opacity(0.3))
                    .bg(theme::danger().opacity(0.05))
                    .px_3()
                    .py_2()
                    .text_size(px(13.))
                    .text_color(theme::danger_text())
                    .child(error.clone().unwrap_or_default())
                    .into_any_element(),
                _ => match duration_ms {
                    Some(ms) => div()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(tools::format_duration(*ms))
                        .into_any_element(),
                    None => div().into_any_element(),
                },
            },
        }
    }

    pub(crate) fn render_tool(&mut self, item: &ChatItem, working: bool, cx: &mut Context<Self>) -> AnyElement {
        let ItemKind::Tool { name, input, result, streaming } = &item.kind else { return div().into_any_element() };
        if name == "TodoWrite" {
            return render_todos(input);
        }
        let display = tools::display(name, input, &self.cwd);
        let id = item.id.clone();
        let open = self.open_tools.contains(&id);
        let running = result.is_none() && (working || *streaming);
        let failed = result.as_ref().is_some_and(|r| r.is_error);
        let is_task = name == "Task" || name == "Agent";
        let children: Vec<usize> = if is_task {
            self.fold
                .items
                .iter()
                .enumerate()
                .filter(|(_, c)| c.parent_id.as_ref() == Some(&id))
                .map(|(i, _)| i)
                .collect()
        } else {
            Vec::new()
        };
        let toggle_id = id.clone();

        let header = div()
            .id(SharedString::from(format!("{id}:tool")))
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .px_1()
            .py(px(2.))
            .rounded_md()
            .cursor_pointer()
            .text_size(px(13.))
            .hover(|d| d.bg(theme::panel_2()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.open_tools.remove(&toggle_id) {
                    this.open_tools.insert(toggle_id.clone());
                }
                this.list_changed(cx);
            }))
            .child(if running {
                Spinner::new().xsmall().color(theme::working()).into_any_element()
            } else {
                icons::icon(display.icon)
                    .size(px(13.))
                    .text_color(if failed { theme::danger() } else { theme::faint() })
                    .into_any_element()
            })
            .child(div().flex_shrink_0().text_color(theme::fg()).child(display.title.clone()))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(ui::theme::mono_family())
                    .text_size(px(12.))
                    .text_color(theme::faint())
                    .child(display.detail.clone()),
            )
            .when(failed, |d| {
                d.child(div().flex_shrink_0().text_size(px(11.)).text_color(theme::danger()).child("erreur"))
            })
            .when(is_task && !children.is_empty(), |d| {
                d.child(
                    div()
                        .ml_auto()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(format!("{} étapes", children.len())),
                )
            });

        let details = open.then(|| {
            let mut body =
                div().mt_1().ml(px(9.)).pl_3().border_l_1().border_color(theme::line()).flex().flex_col().gap_1p5();
            if let Some(edits) = file_edits(name, input) {
                for (i, (before, after)) in edits.into_iter().enumerate() {
                    body = body.child(diff_view((i == 0).then(|| display.detail.clone()), &before, &after));
                }
            } else if let Some(command) = input.get("command").and_then(Value::as_str) {
                body = body.child(pre(command.to_string(), false));
            } else if is_task {
                if let Some(prompt) = input.get("prompt").and_then(Value::as_str) {
                    body =
                        body.child(div().text_size(px(12.)).text_color(theme::muted()).child(truncated(prompt, 2000)));
                }
            } else if !input.is_empty() && !matches!(name.as_str(), "Read" | "Grep" | "Glob") {
                body = body.child(pre(serde_json::to_string_pretty(input).unwrap_or_default(), false));
            }
            if is_task {
                let rows: Vec<AnyElement> = children.iter().map(|i| self.render_row(*i, working, cx)).collect();
                body = body.children(rows);
            }
            if let Some(result) = result
                && !result.text.trim().is_empty()
                && !matches!(name.as_str(), "Edit" | "MultiEdit" | "Write")
            {
                body = body.child(pre(truncated(&result.text, MAX_OUTPUT_CHARS), result.is_error));
            }
            body
        });
        div().flex().flex_col().child(header).children(details).into_any_element()
    }

    /// The list must re-measure what was opened or closed.
    pub(crate) fn list_changed(&mut self, cx: &mut Context<Self>) {
        let len = self.blocks.len();
        self.list.splice(0..len, len);
        cx.notify();
    }

    pub(crate) fn render_empty(&self) -> Div {
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(icons::icon("sparkles").size(px(22.)).text_color(theme::accent()))
            .child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).child(format!("Nouvelle conversation avec {}", self.agent_name())))
            .child(div().max_w(px(440.)).text_center().font_family(ui::theme::mono_family()).text_size(px(12.)).text_color(theme::faint()).child(store::paths::tildify(&self.cwd)))
            .child(div().mt_2().max_w(px(440.)).text_center().text_size(px(12.)).text_color(theme::muted()).child(if self.caps.terminal {
                format!(
                    "/ pour les commandes et skills, @ pour citer un fichier. {} pour passer la conversation dans un terminal.",
                    if cfg!(target_os = "macos") { "⌘⇧M" } else { "Ctrl+Shift+M" }
                )
            } else {
                "/ pour les commandes, @ pour citer un fichier.".to_string()
            }))
    }

    /// A message's Markdown with its file paths linked (kept until the message changes).
    pub(crate) fn display_text(&mut self, index: usize) -> String {
        let item = &self.fold.items[index];
        let text = match &item.kind {
            ItemKind::User { text, .. } | ItemKind::Text { text, .. } => text,
            _ => return String::new(),
        };
        if let Some((rev, linked)) = self.linked.get(&item.id)
            && *rev == item.rev
        {
            return linked.clone();
        }
        let linked = crate::links::link_file_paths(text, std::path::Path::new(&self.cwd));
        self.linked.insert(item.id.clone(), (item.rev, linked.clone()));
        linked
    }

    /// A user message or an answer, as Markdown with its links working.
    pub(crate) fn message_view(&mut self, index: usize, cx: &mut Context<Self>) -> TextView {
        let id = self.fold.items[index].id.clone();
        let view = match self.find_view(&id) {
            Some(view) => view,
            None => {
                let text = self.display_text(index);
                markdown(SharedString::from(id), &text)
            }
        };
        with_links(view, cx.weak_entity(), &self.cwd)
    }
}

pub(crate) fn foldable(item: &ChatItem) -> bool {
    match &item.kind {
        ItemKind::Thinking { .. } => true,
        ItemKind::Tool { name, .. } => !tools::is_standalone(name),
        _ => false,
    }
}

/// The transcript's blocks, so that each answer is what the eye follows: once a turn is over, the
/// work that led to its answer folds into one line (`open_steps` holds the ones opened); Claude's
/// texts on the way are quieter than its answer; and tool calls in a row fold into one group.
pub fn blocks_of(items: &[ChatItem], open_steps: &HashSet<String>) -> Vec<Block> {
    let mut blocks = Vec::new();
    // The main conversation's rows since your last message.
    let mut turn: Vec<usize> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        if item.parent_id.is_some() {
            continue;
        }
        match &item.kind {
            // A message sent closes the turn before it (read back from the history, turns have no
            // end row); one still waiting doesn't.
            ItemKind::User { state, .. } => {
                let over = if *state == UserState::Sent { End::Over(None) } else { End::Going };
                lay_out_turn(items, &std::mem::take(&mut turn), over, open_steps, &mut blocks);
                blocks.push(Block::Row(i));
            }
            ItemKind::Command { .. } => {
                lay_out_turn(items, &std::mem::take(&mut turn), End::Over(None), open_steps, &mut blocks);
                blocks.push(Block::Row(i));
            }
            ItemKind::Turn { .. } => {
                lay_out_turn(items, &std::mem::take(&mut turn), End::Over(Some(i)), open_steps, &mut blocks)
            }
            _ => turn.push(i),
        }
    }
    lay_out_turn(items, &turn, End::Going, open_steps, &mut blocks);
    blocks
}

/// Whether a turn is over, with its end row when it has one.
enum End {
    Going,
    Over(Option<usize>),
}

fn lay_out_turn(items: &[ChatItem], rows: &[usize], end: End, open: &HashSet<String>, out: &mut Vec<Block>) {
    let is_text = |i: &usize| matches!(&items[*i].kind, ItemKind::Text { text, .. } if !text.trim().is_empty());
    let answer = rows.iter().rposition(is_text);
    // Notices (errors, warnings, what Claude Code says) stay in sight.
    let is_notice = |i: &usize| matches!(items[*i].kind, ItemKind::Notice { .. });
    let before = &rows[..answer.unwrap_or(rows.len())];
    let steps: Vec<usize> = before.iter().copied().filter(|i| !is_notice(i)).collect();
    let worked = steps.iter().any(|i| matches!(items[*i].kind, ItemKind::Tool { .. }));
    match end {
        End::Over(turn) if worked => {
            let id = format!("steps:{}", items[steps[0]].id);
            let opened = open.contains(&id);
            out.push(Block::Steps { id, items: steps.clone(), turn, open: opened });
            if opened {
                group_runs(items, &steps, None, out);
            }
            out.extend(before.iter().copied().filter(is_notice).map(Block::Row));
            if let Some(answer) = answer {
                out.push(Block::Row(rows[answer]));
                group_runs(items, &rows[answer + 1..], None, out);
            }
            // The duration is on the steps' line; an error still shows.
            let failed = |e: &usize| matches!(items[*e].kind, ItemKind::Turn { outcome: Outcome::Error, .. });
            out.extend(turn.filter(failed).map(Block::Row));
        }
        End::Over(turn) => {
            group_runs(items, rows, answer.map(|a| rows[a]), out);
            out.extend(turn.map(Block::Row));
        }
        // The last text so far is the answer, or will be.
        End::Going => group_runs(items, rows, answer.map(|a| rows[a]), out),
    }
}

/// Rows in order: tool calls in a row (and Claude's thinking between them) fold into one group once
/// there are two of them; Claude's texts are asides, but for its `answer`.
fn group_runs(items: &[ChatItem], rows: &[usize], answer: Option<usize>, out: &mut Vec<Block>) {
    let mut run: Vec<usize> = Vec::new();
    let flush = |run: &mut Vec<usize>, out: &mut Vec<Block>| {
        let tools = run.iter().filter(|i| matches!(items[**i].kind, ItemKind::Tool { .. })).count();
        if tools >= 2 {
            out.push(Block::Group { id: format!("group:{}", items[run[0]].id), items: std::mem::take(run) });
        } else {
            out.extend(run.drain(..).map(Block::Row));
        }
    };
    for &i in rows {
        if foldable(&items[i]) {
            run.push(i);
            continue;
        }
        flush(&mut run, out);
        out.push(match &items[i].kind {
            ItemKind::Text { text, .. } if !text.trim().is_empty() && Some(i) != answer => Block::Aside(i),
            _ => Block::Row(i),
        });
    }
    flush(&mut run, out);
}

pub(crate) fn pre(text: impl Into<SharedString>, error: bool) -> Div {
    div()
        .w_full()
        .max_h(px(260.))
        .overflow_hidden()
        .rounded(px(9.))
        .border_1()
        .border_color(if error { theme::danger().opacity(0.3) } else { theme::line_strong() })
        .bg(theme::code_bg())
        .px_3()
        .py(px(9.))
        .font_family(ui::theme::mono_family())
        .text_size(px(12.))
        .text_color(if error { theme::danger_text() } else { theme::fg() })
        .child(text.into())
}

pub(crate) fn truncated(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut cut = max;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}\n… ({} caractères de plus)", &text[..cut], text.len() - cut)
}

/// A unified diff of `before` → `after`, line by line.
pub fn diff_view(path: Option<String>, before: &str, after: &str) -> Div {
    let diff = similar::TextDiff::from_lines(before, after);
    let mut lines: Vec<(char, String)> = Vec::new();
    for change in diff.iter_all_changes() {
        let sign = match change.tag() {
            similar::ChangeTag::Delete => '-',
            similar::ChangeTag::Insert => '+',
            similar::ChangeTag::Equal => ' ',
        };
        lines.push((sign, change.value().trim_end_matches('\n').to_string()));
    }
    let added = lines.iter().filter(|(s, _)| *s == '+').count();
    let removed = lines.iter().filter(|(s, _)| *s == '-').count();
    let hidden = lines.len().saturating_sub(MAX_DIFF_LINES);
    lines.truncate(MAX_DIFF_LINES);
    div()
        .w_full()
        .rounded(px(11.))
        .border_1()
        .border_color(theme::line())
        .bg(theme::code_bg())
        .overflow_hidden()
        .child(
            div()
                .flex()
                .gap(px(10.))
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(theme::line())
                .bg(theme::surface())
                .text_size(px(12.5))
                .when_some(path, |d, p| {
                    d.child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_family(ui::theme::mono_family())
                            .text_color(theme::fg())
                            .child(p),
                    )
                })
                .child(div().text_color(theme::done()).child(format!("+{added}")))
                .child(div().text_color(theme::danger()).child(format!("−{removed}"))),
        )
        .child(
            div()
                .max_h(px(320.))
                .overflow_hidden()
                .py_1()
                .font_family(ui::theme::mono_family())
                .text_size(px(12.))
                .children(lines.into_iter().map(|(sign, text)| {
                    let (bg, fg) = match sign {
                        '+' => (theme::done().opacity(0.12), theme::added_text()),
                        '-' => (theme::danger().opacity(0.12), theme::removed_text()),
                        _ => (transparent_black(), theme::muted()),
                    };
                    div()
                        .flex()
                        .bg(bg)
                        .text_color(fg)
                        .px_2()
                        .child(div().w(px(14.)).flex_shrink_0().child(sign.to_string()))
                        .child(div().flex_1().min_w_0().child(text))
                })),
        )
        .when(hidden > 0, |d| {
            d.child(
                div()
                    .px_3()
                    .py_1()
                    .text_size(px(11.))
                    .text_color(theme::faint())
                    .child(format!("… {hidden} lignes de plus")),
            )
        })
}

/// The change a file tool is about to make (or made), as before / after pairs.
pub(crate) fn file_edits(tool: &str, input: &Map<String, Value>) -> Option<Vec<(String, String)>> {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let input_value = Value::Object(input.clone());
    match tool {
        "Write" => Some(vec![(String::new(), text(&input_value, "content"))]),
        "Edit" => Some(vec![(text(&input_value, "old_string"), text(&input_value, "new_string"))]),
        "MultiEdit" => input
            .get("edits")
            .and_then(Value::as_array)
            .map(|edits| edits.iter().map(|e| (text(e, "old_string"), text(e, "new_string"))).collect()),
        _ => None,
    }
}

pub(crate) fn markdown(id: impl Into<ElementId>, text: &str) -> TextView {
    TextView::markdown(id, text.to_string()).selectable(true)
}

/// Web links go to the browser; links to files (and file paths in `code`) to the editor.
pub(crate) fn with_links(view: TextView, chat: WeakEntity<ChatView>, cwd: &str) -> TextView {
    let cwd = std::path::PathBuf::from(cwd);
    view.on_link_click(move |url, _, _, cx| match crate::links::file_target(url, &cwd) {
        Some(target) => {
            let _ = chat.update(cx, |_, cx| cx.emit(ChatViewEvent::OpenFile(target)));
        }
        None if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") => {
            cx.open_url(url)
        }
        None => {}
    })
}

pub(crate) fn render_todos(input: &Map<String, Value>) -> AnyElement {
    let todos = input.get("todos").and_then(Value::as_array).cloned().unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .rounded_md()
        .border_1()
        .border_color(theme::line())
        .bg(theme::panel())
        .px_3()
        .py_2()
        .child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(theme::faint()).child("TÂCHES"))
        .children(todos.iter().map(|todo| {
            let status = todo["status"].as_str().unwrap_or("pending");
            let text = todo["content"].as_str().or(todo["activeForm"].as_str()).unwrap_or_default().to_string();
            let (mark, color) = match status {
                "completed" => ("✓", theme::done()),
                "in_progress" => ("●", theme::working()),
                _ => ("○", theme::faint()),
            };
            div().flex().gap_2().text_size(px(13.)).child(div().w(px(12.)).text_color(color).child(mark)).child(
                div()
                    .map(|d| {
                        if status == "completed" {
                            d.text_color(theme::faint()).line_through()
                        } else {
                            d.text_color(theme::fg())
                        }
                    })
                    .child(text),
            )
        }))
        .into_any_element()
}
