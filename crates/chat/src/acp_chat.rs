//! The chat with an ACP agent (Gemini, Codex…): starting it on a new or saved session, sending
//! prompts one turn at a time (messages typed meanwhile wait their turn), answering its permission
//! requests, and the choices it offers (mode, model…). The rows themselves come from `fold::acp`.

use std::collections::VecDeque;

use agents::acp::AcpProfile;
use fold::{Outcome, acp_tool_row};

use super::*;
use crate::acp::{AUTH_REQUIRED, AcpEvent, AcpProcess, Incoming, PROTOCOL_VERSION, RpcError};

/// A choice the agent offers for its session: a mode (`session/set_mode`) or a config option
/// (`session/set_config_option`): model, reasoning level…
#[derive(Clone, Debug)]
pub(crate) struct AcpChoice {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) category: String,
    pub(crate) current: String,
    /// (value, name)
    pub(crate) values: Vec<(String, String)>,
    /// A session mode rather than a config option.
    pub(crate) mode: bool,
}

impl AcpChoice {
    pub(crate) fn current_name(&self) -> String {
        self.values.iter().find(|(v, _)| *v == self.current).map(|(_, n)| n.clone()).unwrap_or(self.current.clone())
    }
}

/// What an ACP chat keeps besides the rows.
#[derive(Default)]
pub(crate) struct AcpChat {
    /// The agent's session, once `session/new` or `session/load` answered.
    session: Option<String>,
    /// Messages waiting for the turn under way: (uuid, prompt blocks).
    queue: VecDeque<(String, Value)>,
    /// The prompt under way, and when it went.
    in_flight: Option<Instant>,
    /// Permission requests by the id the cards use: (JSON-RPC id, the options offered).
    permissions: HashMap<String, (Value, Vec<Value>)>,
    /// `session/load` reads the conversation back: shown when the chat has nothing yet, else skipped.
    replaying: Option<bool>,
    images: bool,
    pub(crate) choices: Vec<AcpChoice>,
}

impl ChatView {
    pub(crate) fn acp_profile(&self) -> Option<&'static AcpProfile> {
        agents::acp::profile(self.kind)
    }

    /// Starts the agent, then opens its session: the saved one when it can load it, else a new one.
    pub(super) fn start_acp(&mut self, profile: &'static AcpProfile, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        let saved = self.session_id.clone();
        let not_before = self.not_before.take();
        let name = self.kind.label();
        let task = cx.spawn(async move |this, cx| {
            if let Some(at) = not_before {
                let wait = at.saturating_duration_since(Instant::now());
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
            }
            let started = cx
                .background_executor()
                .spawn({
                    let cwd = cwd.clone();
                    async move {
                        let command = profile.resolve().map_err(anyhow::Error::msg)?;
                        AcpProcess::start(command, &cwd, name)
                    }
                })
                .await;
            let process = match started {
                Ok(p) => p,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.acp_failed(format!("{error:#}"), cx));
                    return;
                }
            };
            let events = process.events.clone();
            let _ = this.update(cx, |this, _| this.acp = Some(process.clone()));
            let reader = cx.spawn({
                let this = this.clone();
                let process = process.clone();
                async move |cx| {
                    while let Ok(event) = events.recv().await {
                        if this.update(cx, |this, cx| this.on_acp_event(&process, event, cx)).is_err() {
                            break;
                        }
                    }
                }
            });

            let init = process
                .request(
                    "initialize",
                    json!({
                        "protocolVersion": PROTOCOL_VERSION,
                        // Files and terminals stay the agent's: it reads, writes and runs on its own.
                        "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
                        "clientInfo": {"name": "capitaine", "version": env!("CARGO_PKG_VERSION")},
                    }),
                )
                .recv()
                .await
                .unwrap_or_else(|_| Err(stopped(name)));
            let init = match init {
                Ok(init) => init,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.acp_failed(this.acp_error(&error), cx));
                    return;
                }
            };
            let capabilities = &init["agentCapabilities"];
            let images = capabilities["promptCapabilities"]["image"] == true;
            let can_load = capabilities["loadSession"] == true;

            let mut opened = None;
            if let Some(id) = saved.filter(|_| can_load) {
                let shown = this.update(cx, |this, _| this.fold.items.is_empty()).unwrap_or(false);
                let _ = this.update(cx, |this, _| this.acp_state.replaying = Some(shown));
                let params = json!({"sessionId": id, "cwd": cwd, "mcpServers": []});
                let answer = process.request("session/load", params).recv().await.unwrap_or_else(|_| Err(stopped(name)));
                let _ = this.update(cx, |this, cx| {
                    this.acp_state.replaying = None;
                    this.fold.settle_streaming();
                    if let Err(error) = &answer {
                        this.notice(
                            Tone::Warning,
                            &format!("Conversation précédente introuvable ({error}) : une nouvelle commence."),
                            cx,
                        );
                    }
                });
                opened = answer.ok().map(|result| (id, result));
            }
            let opened = match opened {
                Some(opened) => Ok(opened),
                None => {
                    let params = json!({"cwd": cwd, "mcpServers": []});
                    match process.request("session/new", params).recv().await.unwrap_or_else(|_| Err(stopped(name))) {
                        Ok(result) => match result["sessionId"].as_str() {
                            Some(id) => Ok((id.to_string(), result)),
                            None => Err(RpcError { code: 0, message: format!("{name} n’a pas ouvert de session.") }),
                        },
                        Err(error) => Err(error),
                    }
                }
            };
            let _ = this.update(cx, |this, cx| match opened {
                Ok((id, result)) => {
                    this.session_id = Some(id.clone());
                    this.acp_state.session = Some(id);
                    this.acp_state.images = images;
                    this.acp_state.choices = parse_choices(&result);
                    this.status = if this.fold.has_queued() { Status::Working } else { Status::Ready };
                    let first = this.fold.items.iter().find_map(|i| match &i.kind {
                        ItemKind::User { text, .. } => Some(text.clone()),
                        _ => None,
                    });
                    if let Some(text) = first {
                        this.set_title_from(&text, cx);
                    }
                    this.pump_acp(cx);
                    this.flush(cx);
                    cx.emit(ChatViewEvent::StatusChanged);
                }
                Err(error) => {
                    let message = this.acp_error(&error);
                    this.acp_failed(message, cx);
                }
            });
            reader.await;
        });
        self._tasks.push(task);
    }

    /// The agent couldn't start or open its session.
    fn acp_failed(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(p) = self.acp.take() {
            p.stop();
        }
        self.status = Status::Exited;
        self.error = Some(message.clone());
        self.notice(Tone::Error, &message, cx);
        cx.emit(ChatViewEvent::StatusChanged);
    }

    /// An error as the user should read it: signing in comes with what to run.
    fn acp_error(&self, error: &RpcError) -> String {
        let lower = error.message.to_lowercase();
        if error.code == AUTH_REQUIRED || lower.contains("auth") || lower.contains("login") || lower.contains("sign in")
        {
            let login = self.acp_profile().map(|p| p.login).unwrap_or_default();
            return format!(
                "{} n’est pas connecté : lance « {login} » dans un terminal pour te connecter, puis relance ce chat.",
                self.kind.label()
            );
        }
        error.message.clone()
    }

    /// What the agent sent, in order; `process` is the one that sent it (answers go back to it).
    pub(super) fn on_acp_event(&mut self, process: &Arc<AcpProcess>, event: AcpEvent, cx: &mut Context<Self>) {
        let current = self.acp.as_ref().is_some_and(|p| Arc::ptr_eq(p, process));
        match event {
            AcpEvent::Messages(messages) => {
                for message in messages {
                    match message {
                        Incoming::Response(id, answer) => process.resolve(id, answer),
                        // A stopped agent's last words are dropped.
                        _ if !current => {}
                        Incoming::Notification(method, params) if method == "session/update" => {
                            self.on_acp_update(&params["update"], cx)
                        }
                        Incoming::Request(id, _, params) => self.on_acp_permission(id, &params),
                        Incoming::Notification(..) => {}
                    }
                }
                cx.emit(ChatViewEvent::StatusChanged);
                self.flush(cx);
            }
            AcpEvent::Exit(_) if !current => {}
            AcpEvent::Exit(reason) => {
                self.fold.settle_streaming();
                if let Some(reason) = &reason {
                    self.fold.add_notice(Tone::Error, reason, false);
                }
                self.acp = None;
                self.acp_state.session = None;
                self.acp_state.in_flight = None;
                self.acp_state.permissions.clear();
                self.status = Status::Exited;
                self.error = reason;
                self.permissions.clear();
                self.activity = None;
                self.flush(cx);
                cx.emit(ChatViewEvent::StatusChanged);
            }
        }
    }

    fn on_acp_update(&mut self, update: &Value, cx: &mut Context<Self>) {
        match self.acp_state.replaying {
            // The conversation read back is already on screen.
            Some(false) => return,
            Some(true) => {}
            None => {}
        }
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "current_mode_update" => {
                if let (Some(mode), Some(choice)) =
                    (update["currentModeId"].as_str(), self.acp_state.choices.iter_mut().find(|c| c.mode))
                {
                    choice.current = mode.to_string();
                }
                return;
            }
            "config_option_update" => {
                let modes = self.acp_state.choices.iter().find(|c| c.mode).cloned();
                self.acp_state.choices = parse_choices(&json!({"configOptions": update["configOptions"]}));
                self.acp_state.choices.extend(modes);
                return;
            }
            "session_info_update" => {
                if let Some(title) = update["title"].as_str().filter(|t| !t.trim().is_empty()) {
                    self.set_title_from(title, cx);
                }
                return;
            }
            _ => {}
        }
        let signals = self.fold.apply_acp(update, self.acp_state.replaying.is_some());
        // ACP modes aren't Claude's permission modes: they're kept with the choices above.
        let signals = Signals { permission_mode: None, ..signals };
        self.apply_signals(signals, cx);
    }

    /// `session/request_permission`: a card like Claude's, its answer mapped onto the options offered.
    fn on_acp_permission(&mut self, id: Value, params: &Value) {
        let call = &params["toolCall"];
        let Some(call_id) = call["toolCallId"].as_str() else { return };
        let mut update = call.clone();
        update["sessionUpdate"] = json!("tool_call_update");
        self.fold.apply_acp(&update, false);
        let (tool_name, input) = self.fold.acp_tool_shape(call_id).unwrap_or_else(|| fold::acp_tool_shape_of(call));
        let options: Vec<Value> = params["options"].as_array().cloned().unwrap_or_default();
        let always = options.iter().any(|o| o["kind"] == "allow_always");
        let request_id = format!("acp:{id}");
        let description = call["title"].as_str().filter(|t| *t != tool_name).map(String::from);
        self.acp_state.permissions.insert(request_id.clone(), (id, options));
        self.permissions.push(Permission {
            request_id,
            tool_name,
            input,
            tool_use_id: Some(acp_tool_row(call_id)),
            // "Toujours autoriser", with no rule to name: the agent keeps what it means.
            suggestions: if always { vec![json!({"type": "addRules", "rules": [{}]})] } else { Vec::new() },
            blocked_path: None,
            description,
            decision_reason: None,
            agent_id: None,
            agent: self.kind.label(),
        });
    }

    /// The card's answer (Claude's shape) as the option the agent offered; a remark made while
    /// refusing follows as the next message.
    pub(super) fn answer_acp_permission(&mut self, request_id: &str, response: &Value, cx: &mut Context<Self>) {
        let Some((id, options)) = self.acp_state.permissions.remove(request_id) else { return };
        let wanted: &[&str] = match response["behavior"].as_str() {
            Some("allow") if response.get("updatedPermissions").is_some() => &["allow_always", "allow_once"],
            Some("allow") => &["allow_once", "allow_always"],
            _ => &["reject_once", "reject_always"],
        };
        let option = wanted.iter().find_map(|k| options.iter().find(|o| o["kind"] == *k));
        let outcome = match option.and_then(|o| o["optionId"].as_str()) {
            Some(option) => json!({"outcome": "selected", "optionId": option}),
            None => json!({"outcome": "cancelled"}),
        };
        if let Some(process) = &self.acp {
            process.respond(&id, json!({"outcome": outcome}));
        }
        let remark = response["message"].as_str().and_then(|m| m.split_once(" Sa remarque : ")).map(|(_, r)| r.trim());
        if let Some(remark) = remark.filter(|r| !r.is_empty()) {
            let remark = remark.to_string();
            self.send_with(&remark, Vec::new(), cx);
        }
    }

    /// A message for the agent: sent now, or after the turn under way.
    pub(super) fn deliver_acp(&mut self, uuid: String, content: Value, cx: &mut Context<Self>) {
        let mut prompt = Vec::new();
        let mut dropped = 0;
        for block in content.as_array().cloned().unwrap_or_default() {
            match block["type"].as_str() {
                Some("text") => prompt.push(json!({"type": "text", "text": block["text"]})),
                Some("image") if self.acp_state.images => prompt.push(json!({
                    "type": "image",
                    "mimeType": block["source"]["media_type"],
                    "data": block["source"]["data"],
                })),
                Some("image") => dropped += 1,
                _ => {}
            }
        }
        if dropped > 0 {
            self.notice(
                Tone::Warning,
                &format!("{} ne lit pas les images : elles n’ont pas été envoyées.", self.kind.label()),
                cx,
            );
        }
        self.acp_state.queue.push_back((uuid, Value::Array(prompt)));
        self.status = Status::Working;
        if self.acp.is_none() {
            self.ensure_started(cx);
        }
        self.pump_acp(cx);
    }

    /// Sends the next waiting message when the agent is free.
    fn pump_acp(&mut self, cx: &mut Context<Self>) {
        if self.acp_state.in_flight.is_some() || !matches!(self.status, Status::Ready | Status::Working) {
            return;
        }
        let (Some(process), Some(session)) = (self.acp.clone(), self.acp_state.session.clone()) else { return };
        let Some((uuid, prompt)) = self.acp_state.queue.pop_front() else { return };
        self.fold.mark_sent(&uuid);
        self.acp_state.in_flight = Some(Instant::now());
        self.status = Status::Working;
        self.idle_seen = false;
        let answer = process.request("session/prompt", json!({"sessionId": session, "prompt": prompt}));
        let name = self.kind.label();
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.recv().await.unwrap_or_else(|_| Err(stopped(name)));
            let _ = this.update(cx, |this, cx| this.acp_turn_ended(answer, cx));
        });
        self._tasks.push(task);
        cx.emit(ChatViewEvent::StatusChanged);
    }

    fn acp_turn_ended(&mut self, answer: Result<Value, RpcError>, cx: &mut Context<Self>) {
        let started = self.acp_state.in_flight.take();
        let duration = started.map(|s| s.elapsed().as_millis() as u64);
        let (outcome, error) = match &answer {
            Ok(result) => match result["stopReason"].as_str().unwrap_or("end_turn") {
                "cancelled" => (Outcome::Cancelled, None),
                "refusal" => (Outcome::Error, Some(format!("{} a refusé de continuer.", self.kind.label()))),
                "max_tokens" => (Outcome::Error, Some("Réponse coupée : limite de longueur atteinte.".to_string())),
                "max_turn_requests" => (Outcome::Error, Some("Arrêté : trop d’étapes pour un seul tour.".to_string())),
                _ => (Outcome::Success, None),
            },
            // The agent stopped: its exit says why.
            Err(_) if self.acp.is_none() => return,
            Err(error) => (Outcome::Error, Some(self.acp_error(error))),
        };
        self.fold.end_acp_turn(duration, outcome, error);
        // A request left unanswered when the turn ended is moot.
        self.permissions.retain(|p| !self.acp_state.permissions.contains_key(&p.request_id));
        self.acp_state.permissions.clear();
        if self.acp_state.queue.is_empty() {
            self.turn_over();
        } else {
            self.pump_acp(cx);
        }
        self.flush(cx);
        cx.emit(ChatViewEvent::StatusChanged);
    }

    /// Stops the turn under way (`session/cancel`); the messages waiting for it go with it.
    pub(super) fn interrupt_acp(&mut self, cx: &mut Context<Self>) {
        let waiting: Vec<String> = self.acp_state.queue.drain(..).map(|(uuid, _)| uuid).collect();
        self.fold.cancel_queued(&waiting);
        if let Some(process) = &self.acp {
            // Asked to stop, the agent expects its open requests answered as cancelled.
            for (_, (id, _)) in self.acp_state.permissions.drain() {
                process.respond(&id, json!({"outcome": {"outcome": "cancelled"}}));
            }
            if let Some(session) = &self.acp_state.session {
                process.notify("session/cancel", json!({"sessionId": session}));
            }
        }
        self.permissions.retain(|p| !p.request_id.starts_with("acp:"));
        if self.acp_state.in_flight.is_none() {
            self.turn_over();
        }
        self.flush(cx);
        cx.emit(ChatViewEvent::StatusChanged);
    }

    /// One of the agent's choices changed in the composer.
    pub(crate) fn set_acp_choice(&mut self, id: String, value: String, cx: &mut Context<Self>) {
        let Some(choice) = self.acp_state.choices.iter_mut().find(|c| c.id == id) else { return };
        let previous = std::mem::replace(&mut choice.current, value.clone());
        let mode = choice.mode;
        cx.notify();
        let (Some(process), Some(session)) = (self.acp.clone(), self.acp_state.session.clone()) else { return };
        let answer = if mode {
            process.request("session/set_mode", json!({"sessionId": session, "modeId": value}))
        } else {
            process.request("session/set_config_option", json!({"sessionId": session, "configId": id, "value": value}))
        };
        let name = self.kind.label();
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.recv().await.unwrap_or_else(|_| Err(stopped(name)));
            let _ = this.update(cx, |this, cx| match answer {
                Ok(result) if result["configOptions"].is_array() => {
                    let modes = this.acp_state.choices.iter().find(|c| c.mode).cloned();
                    this.acp_state.choices = parse_choices(&result);
                    this.acp_state.choices.extend(modes);
                    cx.notify();
                }
                Ok(_) => {}
                Err(error) => {
                    if let Some(choice) = this.acp_state.choices.iter_mut().find(|c| c.id == id) {
                        choice.current = previous;
                    }
                    this.notice(Tone::Warning, &format!("Changement impossible : {error}"), cx);
                }
            });
        });
        self._tasks.push(task);
    }

    pub(crate) fn acp_choices(&self) -> &[AcpChoice] {
        &self.acp_state.choices
    }

    pub(super) fn stop_acp(&mut self) {
        if let Some(p) = self.acp.take() {
            p.stop();
        }
        self.acp_state.session = None;
        self.acp_state.in_flight = None;
        self.acp_state.permissions.clear();
    }
}

fn stopped(name: &str) -> RpcError {
    RpcError { code: 0, message: format!("{name} s’est arrêté.") }
}

/// The modes and select options a session offers, the model first.
fn parse_choices(result: &Value) -> Vec<AcpChoice> {
    let mut choices: Vec<AcpChoice> = result["configOptions"]
        .as_array()
        .map(|options| {
            options
                .iter()
                .filter(|o| o["type"] == "select")
                .filter_map(|o| {
                    let values: Vec<(String, String)> = o["options"]
                        .as_array()?
                        .iter()
                        .flat_map(|entry| match entry["options"].as_array() {
                            Some(group) => group.clone(),
                            None => vec![entry.clone()],
                        })
                        .filter_map(|v| {
                            let value = v["value"].as_str()?.to_string();
                            let name = v["name"].as_str().map(String::from).unwrap_or(value.clone());
                            Some((value, name))
                        })
                        .collect();
                    (values.len() > 1).then(|| AcpChoice {
                        id: o["id"].as_str().unwrap_or_default().to_string(),
                        label: o["name"].as_str().unwrap_or_default().to_string(),
                        category: o["category"].as_str().unwrap_or_default().to_string(),
                        current: o["currentValue"].as_str().unwrap_or_default().to_string(),
                        values,
                        mode: false,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let modes = &result["modes"];
    let has_mode = choices.iter().any(|c| c.category == "mode");
    if !has_mode && let Some(available) = modes["availableModes"].as_array().filter(|m| m.len() > 1) {
        choices.push(AcpChoice {
            id: "mode".into(),
            label: "Mode".into(),
            category: "mode".into(),
            current: modes["currentModeId"].as_str().unwrap_or_default().to_string(),
            values: available
                .iter()
                .filter_map(|m| {
                    let id = m["id"].as_str()?.to_string();
                    Some((id.clone(), m["name"].as_str().map(String::from).unwrap_or(id)))
                })
                .collect(),
            mode: true,
        });
    }
    let rank = |c: &AcpChoice| match c.category.as_str() {
        "model" => 0,
        "mode" => 1,
        "thought_level" => 2,
        _ => 3,
    };
    choices.sort_by_key(rank);
    choices
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's own `test` macro would shadow Rust's.
    use super::{Value, json, parse_choices};

    #[test]
    fn choices_from_modes_and_options() {
        let pick = |value: &str, name: &str| json!({"value": value, "name": name});
        let select = |id: &str, category: &str, current: &str, options: Value| {
            let mut o = json!({"id": id, "name": id, "type": "select"});
            o["category"] = json!(category);
            o["currentValue"] = json!(current);
            o["options"] = options;
            o
        };
        let modes = json!({"currentModeId": "default", "availableModes": [
            {"id": "default", "name": "Default"},
            {"id": "yolo", "name": "YOLO"},
        ]});
        let effort = select("effort", "thought_level", "low", json!([pick("low", "Low"), pick("high", "High")]));
        let group = json!({"group": "g", "name": "G", "options": [pick("a", "A"), pick("b", "B")]});
        let model = select("model", "model", "a", json!([group]));
        let flag = json!({"id": "flag", "name": "Flag", "type": "boolean", "currentValue": true});
        let result = json!({"sessionId": "s", "modes": modes, "configOptions": [effort, model, flag]});
        let choices = parse_choices(&result);
        let ids: Vec<&str> = choices.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["model", "mode", "effort"]);
        assert_eq!(choices[0].current_name(), "A");
        assert!(choices[1].mode);
    }
}
