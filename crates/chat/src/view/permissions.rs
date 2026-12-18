//! The cards Claude waits on: a tool to allow, a question to answer, a plan to approve.

use super::*;

impl ChatView {
    pub(crate) fn card(
        &self,
        icon: &'static str,
        title: impl Into<SharedString>,
        subtitle: Option<&'static str>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .rounded(px(14.))
            .border_1()
            .border_color(theme::tint(theme::waiting(), 0.45))
            .bg(theme::tint(theme::waiting(), 0.06))
            .p(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(icons::icon(icon).size(px(16.)).text_color(theme::waiting()))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
                    .when_some(subtitle, |d, s| {
                        d.child(div().text_size(px(12.)).text_color(theme::faint()).child(format!("· {s}")))
                    }),
            )
    }

    pub(crate) fn render_permission(
        &mut self,
        permission: &Permission,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match permission.tool_name.as_str() {
            "AskUserQuestion" => self.render_question(permission, window, cx),
            "ExitPlanMode" => self.render_plan(permission, active, window, cx),
            _ => self.render_tool_permission(permission, active, window, cx),
        }
    }

    pub(crate) fn render_tool_permission(
        &mut self,
        permission: &Permission,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let display = tools::display(&permission.tool_name, &permission.input, &self.cwd);
        let command = permission.input.get("command").and_then(Value::as_str).map(String::from);
        let rules: Vec<Value> = permission
            .suggestions
            .iter()
            .filter(|s| s["type"] == "addRules" || s["type"] == "addDirectories")
            .cloned()
            .collect();
        let always = always_label(permission, &self.cwd);
        let refusing =
            self.refusing.as_ref().filter(|(id, _)| *id == permission.request_id).map(|(_, input)| input.clone());
        let id = permission.request_id.clone();
        let input = permission.input.clone();

        let mut card = self.card(
            "shield-alert",
            tools::permission_title(&permission.tool_name, permission.agent),
            permission.agent_id.as_ref().map(|_| "demandé par un sous-agent"),
        );
        card = if let Some(command) = &command {
            card.child(pre(command.clone(), false))
        } else if let Some(edits) = file_edits(&permission.tool_name, &permission.input) {
            card.child(
                div().flex().flex_col().gap_1p5().children(
                    edits
                        .into_iter()
                        .enumerate()
                        .map(|(i, (b, a))| diff_view((i == 0).then(|| display.detail.clone()), &b, &a)),
                ),
            )
        } else if !display.detail.is_empty() {
            card.child(div().font_family(ui::theme::mono_family()).text_size(px(12.)).child(display.detail.clone()))
        } else {
            card
        };
        if let Some(description) = permission
            .description
            .as_ref()
            .filter(|d| Some(*d) != command.as_ref() && d.trim() != display.detail.trim())
        {
            card = card.child(div().text_size(px(12.)).text_color(theme::muted()).child(description.clone()));
        }
        if let Some(reason) = &permission.decision_reason {
            card = card.child(div().text_size(px(12.)).text_color(theme::faint()).child(reason.clone()));
        }
        if let Some(path) = &permission.blocked_path {
            let short = tools::short_path(path, &self.cwd);
            if short.trim_start_matches("./") != display.detail.trim_start_matches("./") {
                card = card.child(
                    div().text_size(px(12.)).text_color(theme::faint()).child(format!("Chemin concerné : {short}")),
                );
            }
        }
        let actions = match refusing {
            Some(feedback) => {
                let (deny_id, f2) = (id.clone(), feedback.clone());
                div().flex().items_center().gap_2().child(div().flex_1().child(Input::new(&feedback))).child(
                    button(SharedString::from(format!("{id}:deny")), "Refuser", ButtonTone::Danger).on_click(
                        cx.listener(move |this, _, window, cx| {
                            let text = f2.read(cx).value().trim().to_string();
                            let message = if text.is_empty() {
                                DENIED.to_string()
                            } else {
                                format!("{DENIED} Sa remarque : {text}")
                            };
                            this.answer_permission(&deny_id, json!({"behavior": "deny", "message": message}), cx);
                            this.focus(window, cx);
                        }),
                    ),
                )
            }
            None => {
                let (allow_id, allow_input) = (id.clone(), input.clone());
                let (always_id, always_input) = (id.clone(), input.clone());
                let refuse_id = id.clone();
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        button(SharedString::from(format!("{id}:allow")), "Autoriser", ButtonTone::Primary)
                            .when(active, |d| d.child(kbd("Entrée", true)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.answer_permission(&allow_id, json!({"behavior": "allow", "updatedInput": allow_input}), cx);
                                this.focus(window, cx);
                            })),
                    )
                    .when(!rules.is_empty(), |d| {
                        // Session only: nothing is written to the project's settings files.
                        let rules: Vec<Value> = rules
                            .iter()
                            .map(|r| {
                                let mut r = r.clone();
                                r["destination"] = json!("session");
                                r
                            })
                            .collect();
                        d.child(button(SharedString::from(format!("{id}:always")), always.clone(), ButtonTone::Secondary).on_click(cx.listener(move |this, _, window, cx| {
                            this.answer_permission(&always_id, json!({"behavior": "allow", "updatedInput": always_input, "updatedPermissions": rules}), cx);
                            this.focus(window, cx);
                        })))
                    })
                    .child(
                        button(SharedString::from(format!("{id}:refuse")), "Refuser…", ButtonTone::Danger)
                            .when(active, |d| d.child(kbd("Échap", false)))
                            .on_click(cx.listener(move |this, _, window, cx| this.start_refusing(&refuse_id, window, cx))),
                    )
            }
        };
        let _ = window;
        card.child(actions).into_any_element()
    }

    pub(crate) fn start_refusing(&mut self, request_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = format!("Dire à {} quoi faire à la place (facultatif)", self.agent_name());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let id = request_id.to_string();
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &gpui_kit::component::input::InputEvent, window, cx| {
                if let gpui_kit::component::input::InputEvent::PressEnter { .. } = event {
                    let text = input.read(cx).value().trim().to_string();
                    let message =
                        if text.is_empty() { DENIED.to_string() } else { format!("{DENIED} Sa remarque : {text}") };
                    this.answer_permission(&id, json!({"behavior": "deny", "message": message}), cx);
                    this.focus(window, cx);
                }
            },
        );
        self._subscriptions.push(sub);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.refusing = Some((request_id.to_string(), input));
        cx.notify();
    }

    pub(crate) fn render_question(
        &mut self,
        permission: &Permission,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let questions: Vec<Value> =
            permission.input.get("questions").and_then(Value::as_array).cloned().unwrap_or_default();
        let request = permission.request_id.clone();
        let mut card = self.card("circle-question-mark", format!("{} te pose une question", self.agent_name()), None);
        let mut complete = true;
        let mut answers = Map::new();
        for (qi, question) in questions.iter().enumerate() {
            let multi = question["multiSelect"] == true;
            let key = (request.clone(), qi);
            let other = self
                .question_other
                .entry(key.clone())
                .or_insert_with(|| cx.new(|cx| InputState::new(window, cx).placeholder("Autre réponse…")))
                .clone();
            let picks = self.question_picks.get(&key).cloned().unwrap_or_default();
            let other_text = other.read(cx).value().trim().to_string();
            let mut chosen = picks.clone();
            if !other_text.is_empty() {
                chosen.push(other_text);
            }
            if chosen.is_empty() {
                complete = false;
            } else {
                let label = question["question"]
                    .as_str()
                    .or(question["header"].as_str())
                    .map(String::from)
                    .unwrap_or(qi.to_string());
                answers.insert(label, if multi { json!(chosen) } else { json!(chosen.last()) });
            }
            let mut block = div().flex().flex_col().gap_1p5();
            if let Some(header) = question["header"].as_str() {
                block = block.child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::faint())
                        .child(header.to_uppercase()),
                );
            }
            block = block
                .child(div().text_size(px(13.)).child(question["question"].as_str().unwrap_or_default().to_string()));
            let options = question["options"].as_array().cloned().unwrap_or_default();
            let mut list = div().flex().flex_col().gap_1();
            for option in options {
                let label = option["label"].as_str().unwrap_or_default().to_string();
                let checked = picks.contains(&label);
                let (k, l) = (key.clone(), label.clone());
                list = list.child(
                    div()
                        .id(SharedString::from(format!("{request}:{qi}:{label}")))
                        .flex()
                        .items_start()
                        .gap_2()
                        .rounded_md()
                        .border_1()
                        .px_2p5()
                        .py_1p5()
                        .cursor_pointer()
                        .map(|d| {
                            if checked {
                                d.border_color(theme::accent().opacity(0.6)).bg(theme::accent().opacity(0.1))
                            } else {
                                d.border_color(theme::line()).hover(|d| d.bg(theme::panel_2()))
                            }
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let picks = this.question_picks.entry(k.clone()).or_default();
                            if multi {
                                if let Some(at) = picks.iter().position(|p| *p == l) {
                                    picks.remove(at);
                                } else {
                                    picks.push(l.clone());
                                }
                            } else {
                                *picks = vec![l.clone()];
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .mt(px(3.))
                                .size(px(12.))
                                .flex_shrink_0()
                                .border_1()
                                .map(|d| if multi { d.rounded_sm() } else { d.rounded_full() })
                                .map(|d| {
                                    if checked {
                                        d.border_color(theme::accent()).bg(theme::accent())
                                    } else {
                                        d.border_color(theme::faint())
                                    }
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(div().text_size(px(13.)).child(label.clone()))
                                .when_some(option["description"].as_str().map(String::from), |d, desc| {
                                    d.child(div().text_size(px(12.)).text_color(theme::muted()).child(desc))
                                }),
                        ),
                );
            }
            list = list.child(Input::new(&other));
            card = card.child(block.child(list));
        }
        let (submit_id, dismiss_id) = (request.clone(), request.clone());
        let input = permission.input.clone();
        card.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    button(SharedString::from(format!("{request}:answer")), "Répondre", ButtonTone::Primary)
                        .when(!complete, |d| d.opacity(0.4))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !complete {
                                return;
                            }
                            let mut updated = input.clone();
                            updated.insert("answers".into(), Value::Object(answers.clone()));
                            this.answer_permission(&submit_id, json!({"behavior": "allow", "updatedInput": updated}), cx);
                            this.focus(window, cx);
                        })),
                )
                .child(button(SharedString::from(format!("{request}:dismiss")), "Ignorer", ButtonTone::Secondary).on_click(cx.listener(move |this, _, window, cx| {
                    this.answer_permission(&dismiss_id, json!({"behavior": "deny", "message": "L’utilisateur a ignoré ces questions. Termine ton tour et attends sa prochaine instruction."}), cx);
                    this.focus(window, cx);
                }))),
        )
        .into_any_element()
    }

    pub(crate) fn render_plan(
        &mut self,
        permission: &Permission,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let plan = permission.input.get("plan").and_then(Value::as_str).unwrap_or_default().to_string();
        let request = permission.request_id.clone();
        if self.plan_feedback.as_ref().is_none_or(|(id, _)| *id != request) {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder("Ce qu’il faut changer dans le plan (facultatif)"));
            self.plan_feedback = Some((request.clone(), input));
        }
        let feedback = self.plan_feedback.as_ref().map(|(_, i)| i.clone()).unwrap();
        let input = permission.input.clone();
        let approve = move |mode: &'static str, id: String, input: Map<String, Value>| {
            move |this: &mut Self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>| {
                // Out of plan mode first, or Claude would keep planning after the approval.
                if this.permission_mode == "plan" {
                    this.set_permission_mode(mode, cx);
                }
                this.answer_permission(&id, json!({"behavior": "allow", "updatedInput": input}), cx);
                this.focus(window, cx);
            }
        };
        let keep_id = request.clone();
        let f2 = feedback.clone();
        self.card("clipboard-list", format!("{} propose un plan", self.agent_name()), None)
            .child(
                div()
                    .id(SharedString::from(format!("{request}:plan")))
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::line())
                    .bg(theme::bg())
                    .px_4()
                    .py_3()
                    .text_size(px(13.))
                    .child(markdown(SharedString::from(format!("{request}:plan-text")), &plan)),
            )
            .child(Input::new(&feedback))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        button(SharedString::from(format!("{request}:approve")), "Approuver", ButtonTone::Primary)
                            .when(active, |d| d.child(kbd("Entrée", true)))
                            .on_click(cx.listener(approve("default", request.clone(), input.clone()))),
                    )
                    .child(button(SharedString::from(format!("{request}:approve-edits")), "Approuver et accepter les modifs", ButtonTone::Secondary).on_click(cx.listener(approve("acceptEdits", request.clone(), input))))
                    .child(button(SharedString::from(format!("{request}:keep")), "Continuer à planifier", ButtonTone::Secondary).on_click(cx.listener(move |this, _, window, cx| {
                        let text = f2.read(cx).value().trim().to_string();
                        let remark = if text.is_empty() { String::new() } else { format!(" Sa remarque : {text}") };
                        this.answer_permission(
                            &keep_id,
                            json!({"behavior": "deny", "message": format!("L’utilisateur veut que tu continues à planifier. Revois le plan et appelle ExitPlanMode à nouveau.{remark}")}),
                            cx,
                        );
                        this.focus(window, cx);
                    }))),
            )
            .into_any_element()
    }

    pub(crate) fn render_bypass_confirm(&self, cx: &mut Context<Self>) -> Div {
        div()
            .mx_4()
            .mb_2()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(theme::danger().opacity(0.4))
            .bg(theme::panel())
            .px_3p5()
            .py_3()
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child("Tout autoriser ?"))
            .child(div().text_size(px(12.)).text_color(theme::muted()).child("Claude lancera des commandes et modifiera des fichiers sans rien demander, pour cette conversation. À réserver aux environnements jetables."))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(button("bypass-yes", "Tout autoriser", ButtonTone::Danger).on_click(cx.listener(|this, _, _, cx| {
                        this.confirming_bypass = false;
                        this.set_permission_mode("bypassPermissions", cx);
                    })))
                    .child(button("bypass-no", "Annuler", ButtonTone::Secondary).on_click(cx.listener(|this, _, _, cx| {
                        this.confirming_bypass = false;
                        cx.notify();
                    }))),
            )
    }
}

/// "Toujours autoriser …" with what the rule covers.
pub(crate) fn always_label(permission: &Permission, cwd: &str) -> String {
    for suggestion in &permission.suggestions {
        if suggestion["type"] == "addRules"
            && let Some(rule) = suggestion["rules"].get(0)
        {
            if let Some(content) = rule["ruleContent"].as_str() {
                let short: String = if content.chars().count() > 40 {
                    format!("{}…", content.chars().take(39).collect::<String>())
                } else {
                    content.to_string()
                };
                return format!("Toujours autoriser « {short} »");
            }
            if let Some(tool) = rule["toolName"].as_str() {
                return format!("Toujours autoriser {tool}");
            }
        }
        if suggestion["type"] == "addDirectories"
            && let Some(dir) = suggestion["directories"].get(0).and_then(Value::as_str)
        {
            let short = tools::short_path(dir, cwd);
            return format!("Toujours autoriser dans {}", if short.is_empty() { "ce dossier".into() } else { short });
        }
    }
    "Toujours autoriser".into()
}
