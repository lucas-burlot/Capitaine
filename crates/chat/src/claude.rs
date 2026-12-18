//! The `claude -p` process behind a chat: starting it (and the conversation to resume),
//! what it sends back, control requests, interrupting and stopping it.

use super::*;

impl ChatView {
    pub(super) fn load_history(&mut self, session_id: String, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            let history = cx.background_executor().spawn(async move { history::read(&session_id) }).await;
            let _ = this.update(cx, |this, cx| {
                let mut replay = ChatFold::default();
                replay.apply(&history.records);
                replay.settle_streaming();
                let first_user = replay.items.iter().find_map(|i| match &i.kind {
                    ItemKind::User { text, .. } => Some(text.clone()),
                    _ => None,
                });
                this.fold.prepend(replay.items);
                this.history_truncated = history.truncated;
                if let Some(text) = first_user {
                    this.set_title_from(&text, cx);
                }
                this.flush(cx);
            });
        });
        self._tasks.push(task);
    }

    /// Starts the agent for the chat if it isn't running.
    pub fn ensure_started(&mut self, cx: &mut Context<Self>) {
        let running = self.process.is_some() || self.acp.is_some();
        if matches!(self.status, Status::Starting | Status::Ready | Status::Working) && running {
            return;
        }
        if self.status == Status::Starting {
            return;
        }
        let was_working = self.status == Status::Working;
        self.status = Status::Starting;
        self.error = None;
        cx.emit(ChatViewEvent::StatusChanged);
        cx.notify();
        if let Some(profile) = self.acp_profile() {
            return self.start_acp(profile, cx);
        }
        let options = process::StartOptions {
            cwd: self.cwd.clone(),
            session_id: self.session_id.clone(),
            model: self.model.clone(),
            permission_mode: Some(self.permission_mode.clone()),
            effort: self.effort.clone(),
            resume_at: self.resume_at.take(),
        };
        let not_before = self.not_before.take();
        let task = cx.spawn(async move |this, cx| {
            if let Some(at) = not_before {
                let wait = at.saturating_duration_since(Instant::now());
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
            }
            let started = cx.background_executor().spawn(async move { ChatProcess::start(options) }).await;
            let process = match started {
                Ok(p) => p,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.status = Status::Exited;
                        this.error = Some(format!("{error:#}"));
                        this.notice(Tone::Error, &format!("{error:#}"), cx);
                        cx.emit(ChatViewEvent::StatusChanged);
                    });
                    return;
                }
            };
            let events = process.events.clone();
            let init = process.control(json!({"subtype": "initialize"}));
            let _ = this.update(cx, |this, _| this.process = Some(process.clone()));
            // Frames from Claude, until it exits.
            let reader = cx.spawn({
                let this = this.clone();
                async move |cx| {
                    while let Ok(event) = events.recv().await {
                        if this.update(cx, |this, cx| this.on_event(event, cx)).is_err() {
                            break;
                        }
                    }
                }
            });
            let answer = init.recv().await.unwrap_or_else(|_| Err("Claude s’est arrêté.".into()));
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(init) => {
                        this.status =
                            if was_working || this.fold.has_queued() { Status::Working } else { Status::Ready };
                        this.commands = parse_commands(&init["commands"]);
                        this.models = parse_models(&init["models"]);
                        this.capabilities = init["capabilities"]
                            .as_array()
                            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                            .unwrap_or_default();
                        // Claude re-asks what was pending when it was restarted.
                        for request in init["pending_permission_requests"].as_array().cloned().unwrap_or_default() {
                            this.add_permission(&request);
                        }
                        if init["account"]["tokenSource"] == "none" && init["account"]["apiKeySource"].is_null() {
                            this.notice(
                                Tone::Error,
                                "Claude Code n’est pas connecté. Bascule ce chat en terminal et lance /login.",
                                cx,
                            );
                        }
                    }
                    Err(error) => {
                        if let Some(p) = this.process.take() {
                            p.stop();
                        }
                        this.status = Status::Exited;
                        this.error = Some(error);
                    }
                }
                cx.emit(ChatViewEvent::StatusChanged);
                cx.notify();
            });
            reader.await;
        });
        self._tasks.push(task);
    }

    pub(super) fn on_event(&mut self, event: ChatEvent, cx: &mut Context<Self>) {
        match event {
            ChatEvent::Messages(messages) => {
                let signals = self.fold.apply(&messages);
                self.apply_signals(signals, cx);
                self.flush(cx);
            }
            ChatEvent::Exit(reason) => {
                self.fold.settle_streaming();
                if let Some(reason) = &reason {
                    self.fold.add_notice(Tone::Error, reason, false);
                }
                self.process = None;
                self.status = Status::Exited;
                self.error = reason;
                self.permissions.clear();
                self.activity = None;
                self.flush(cx);
                cx.emit(ChatViewEvent::StatusChanged);
            }
        }
    }

    pub(super) fn apply_signals(&mut self, signals: Signals, cx: &mut Context<Self>) {
        let before = (self.status, self.permissions.len());
        for request in &signals.permission_requests {
            self.add_permission(request);
        }
        if let Some(id) = signals.session_id {
            self.session_id = Some(id);
        }
        if let Some(model) = signals.model {
            self.active_model = Some(model);
        }
        if let Some(mode) = signals.permission_mode.filter(|m| process::PERMISSION_MODES.contains(&m.as_str())) {
            self.permission_mode = mode;
        }
        if signals.context_tokens.is_some() || signals.reset {
            self.context_tokens = signals.context_tokens;
        }
        if signals.context_window.is_some() {
            self.context_window = signals.context_window;
        }
        if signals.cost_usd.is_some() {
            self.cost_usd = signals.cost_usd;
        }
        if let Some(activity) = signals.activity {
            self.activity = activity;
        }
        if let Some(commands) = signals.commands {
            self.commands = parse_commands(&Value::Array(commands));
        }
        if signals.reset {
            self.history_truncated = false;
            self.titled = false;
        }
        if !signals.cancelled_requests.is_empty() {
            self.permissions.retain(|p| !signals.cancelled_requests.contains(&p.request_id));
        }
        match signals.state.as_deref() {
            Some("running") => {
                self.idle_seen = false;
                if self.status == Status::Ready {
                    self.status = Status::Working;
                }
            }
            Some("idle") if self.status == Status::Working => self.turn_over(),
            _ => {}
        }
        if signals.turn_ended {
            self.turn_over();
        }
        if signals.auth_failed {
            self.notice(
                Tone::Error,
                "Claude Code n’est pas connecté. Bascule ce chat en terminal et lance /login.",
                cx,
            );
        }
        if before != (self.status, self.permissions.len()) || self.status == Status::Working {
            cx.emit(ChatViewEvent::StatusChanged);
        }
    }

    pub(super) fn turn_over(&mut self) {
        self.idle_seen = true;
        // Messages typed during the turn are still queued: Claude goes on with them.
        if !self.fold.has_queued() && self.status == Status::Working {
            self.status = Status::Ready;
            self.activity = None;
            self.unseen_done = true;
        }
    }

    pub(super) fn add_permission(&mut self, message: &Value) {
        let request = &message["request"];
        let Some(request_id) = str_field(message, "request_id") else { return };
        if self.permissions.iter().any(|p| p.request_id == request_id) {
            return;
        }
        self.permissions.push(Permission {
            request_id,
            tool_name: str_field(request, "tool_name").unwrap_or_else(|| "outil".into()),
            input: request["input"].as_object().cloned().unwrap_or_default(),
            tool_use_id: str_field(request, "tool_use_id"),
            suggestions: request["permission_suggestions"].as_array().cloned().unwrap_or_default(),
            blocked_path: str_field(request, "blocked_path"),
            description: str_field(request, "description"),
            decision_reason: str_field(request, "decision_reason"),
            agent_id: str_field(request, "agent_id"),
            agent: self.kind.label(),
        });
    }

    /// Sends a control request once Claude runs, and hands its answer to `then`.
    pub(super) fn control(
        &mut self,
        request: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<Value, String>, &mut Context<Self>) + 'static,
    ) {
        // Control requests are Claude's; the other agents have their own requests (`acp_chat`).
        if !self.kind.is_claude() {
            return then(self, Err(format!("{} ne le permet pas.", self.kind.label())), cx);
        }
        if self.process.is_none() {
            self.ensure_started(cx);
        }
        let task = cx.spawn(async move |this, cx| {
            let process = loop {
                match this.update(cx, |this, _| (this.status, this.process.clone())).ok() {
                    Some((Status::Ready | Status::Working, Some(p))) => break Some(p),
                    Some((Status::Exited, _)) | None => break None,
                    _ => cx.background_executor().timer(Duration::from_millis(50)).await,
                }
            };
            let answer = match process {
                Some(p) => p.control(request).recv().await.unwrap_or_else(|_| Err("Claude s’est arrêté.".into())),
                None => Err("Claude n’a pas pu démarrer.".into()),
            };
            let _ = this.update(cx, |this, cx| then(this, answer, cx));
        });
        self._tasks.push(task);
    }

    pub fn interrupt(&mut self, cx: &mut Context<Self>) {
        if self.status != Status::Working {
            return;
        }
        if !self.kind.is_claude() {
            return self.interrupt_acp(cx);
        }
        let request = if self.capabilities.iter().any(|c| c == "interrupt_cancel_queued_v1") {
            json!({"subtype": "interrupt", "cancel_queued": true})
        } else {
            json!({"subtype": "interrupt"})
        };
        self.control(request, cx, |this, answer, cx| match answer {
            Ok(answer) => {
                let cancelled: Vec<String> = answer["cancelled"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();
                if cancelled.is_empty() {
                    return;
                }
                this.fold.cancel_queued(&cancelled);
                // The turn may already have ended: nothing is left to wait for.
                if this.idle_seen && !this.fold.has_queued() && this.status == Status::Working {
                    this.status = Status::Ready;
                    cx.emit(ChatViewEvent::StatusChanged);
                }
                this.flush(cx);
            }
            Err(error) => this.notice(Tone::Warning, &format!("Interruption impossible : {error}"), cx),
        });
    }

    /// Relaunches Claude after it stopped.
    pub(super) fn restart(&mut self, cx: &mut Context<Self>) {
        self.status = Status::New;
        self.error = None;
        self.ensure_started(cx);
    }

    /// Stops the agent (pane closed or switched to a terminal).
    pub fn stop(&mut self) {
        if let Some(p) = self.process.take() {
            p.stop();
        }
        self.stop_acp();
    }
}

pub(super) fn parse_commands(raw: &Value) -> Vec<CommandInfo> {
    raw.as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| {
                    Some(CommandInfo {
                        name: e["name"].as_str()?.to_string(),
                        description: e["description"].as_str().unwrap_or_default().to_string(),
                        argument_hint: e["argumentHint"].as_str().unwrap_or_default().to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn parse_models(raw: &Value) -> Vec<ModelInfo> {
    raw.as_array()
        .map(|entries| {
            entries
                .iter()
                .filter(|e| e["disabled"] != true)
                .filter_map(|e| {
                    let value = e["value"].as_str()?.to_string();
                    Some(ModelInfo {
                        display_name: e["displayName"].as_str().map(String::from).unwrap_or_else(|| value.clone()),
                        value,
                        effort_levels: e["supportedEffortLevels"]
                            .as_array()
                            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}
