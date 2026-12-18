//! Messages: sending them (with images, or `/model`), answering Claude's prompts, and handing
//! the changed rows to the list.

use super::*;

impl ChatView {
    pub(super) fn notice(&mut self, tone: Tone, text: &str, cx: &mut Context<Self>) {
        self.fold.add_notice(tone, text, false);
        self.flush(cx);
    }

    /// Hands the changed rows to the list, re-measuring from the first block that differs.
    pub(super) fn flush(&mut self, cx: &mut Context<Self>) {
        self.fold.take_changed();
        let blocks = view::blocks_of(&self.fold.items, &self.open_steps);
        let keys: Vec<Vec<(String, u64)>> = blocks.iter().map(|b| b.key(&self.fold.items)).collect();
        let first_changed = keys
            .iter()
            .zip(&self.block_keys)
            .position(|(a, b)| a != b)
            .unwrap_or(keys.len().min(self.block_keys.len()));
        let old_len = self.block_keys.len();
        if first_changed < old_len || keys.len() != old_len {
            self.list.splice(first_changed..old_len, keys.len() - first_changed);
        }
        self.blocks = blocks;
        self.block_keys = keys;
        self.queue_find_refresh(cx);
        cx.notify();
    }

    pub(super) fn set_title_from(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.titled {
            return;
        }
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() || line.starts_with('/') {
            return;
        }
        self.titled = true;
        let title =
            if line.chars().count() > 48 { format!("{}…", line.chars().take(47).collect::<String>()) } else { line };
        cx.emit(ChatViewEvent::Title(title));
    }

    /// Sends what the composer holds (Enter), with its images.
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A suggestion is open: Enter completes it rather than sending.
        if self.accept_suggestion(window, cx) {
            return;
        }
        let text = self.composer.read(cx).value().to_string();
        let text = text.trim_start().trim_end_matches('\n').to_string();
        if text.trim().is_empty() && self.attachments.is_empty() {
            return;
        }
        self.composer.update(cx, |state, cx| state.set_value("", window, cx));
        self.mention_lists = Default::default();
        let images = std::mem::take(&mut self.attachments).into_iter().map(|(image, _)| image).collect();
        self.send_with(&text, images, cx);
    }

    /// Adds images to the next message; returns how many were taken.
    pub(super) fn attach(&mut self, images: Vec<(ChatImage, Arc<Image>)>, cx: &mut Context<Self>) -> usize {
        let count = images.len();
        self.attachments.extend(images);
        cx.notify();
        count
    }

    pub(super) fn send_with(&mut self, text: &str, images: Vec<ChatImage>, cx: &mut Context<Self>) {
        if images.is_empty()
            && self.caps.claude_options
            && let Some(model) =
                text.strip_prefix("/model ").map(str::trim).filter(|m| !m.is_empty() && !m.contains(' '))
            && self.status != Status::Working
        {
            return self.run_model_command(model.to_string(), cx);
        }
        let uuid = uuid::Uuid::new_v4().to_string();
        // Images first, then the mentions' content, then the message: Claude reads slash commands
        // from the last text block.
        let mut blocks: Vec<Value> = images.iter().map(ChatImage::block).collect();
        let message = (!text.trim().is_empty()).then(|| json!({"type": "text", "text": text}));
        self.fold.add_user(text, images, &uuid);
        self.flush(cx);
        self.set_title_from(text, cx);
        self.idle_seen = false;
        self.unseen_done = false;
        if self.status == Status::Ready {
            self.status = Status::Working;
        }
        let named = mentions::parse(text, &self.cwd);
        if named.is_empty() {
            blocks.extend(message);
            self.outbox.push_back((uuid, Some(Value::Array(blocks))));
            self.flush_outbox(cx);
        } else {
            self.outbox.push_back((uuid.clone(), None));
            self.read_mentions(uuid, named, blocks, message, cx);
        }
        cx.emit(ChatViewEvent::StatusChanged);
        cx.notify();
    }

    /// Reads what the message's mentions name, then lets it go (after the messages sent before it).
    fn read_mentions(
        &mut self,
        uuid: String,
        named: Vec<mentions::Mention>,
        mut blocks: Vec<Value>,
        message: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let reading = format!("Lecture de {}…", named.iter().map(|m| m.token()).collect::<Vec<_>>().join(", "));
        self.activity = Some(reading.clone());
        let cwd = self.cwd.clone();
        let task = cx.spawn(async move |this, cx| {
            // Terminals live in the app: they're read here, the rest away from the interface.
            let read_here: Vec<Option<Result<String, String>>> = this
                .update(cx, |this, cx| named.iter().map(|m| this.read_terminal(m, cx)).collect())
                .unwrap_or_default();
            let resolved: Vec<(String, Result<String, String>)> = cx
                .background_executor()
                .spawn(async move {
                    named
                        .iter()
                        .zip(read_here.into_iter().chain(std::iter::repeat(None)))
                        .map(|(m, here)| (m.token(), here.unwrap_or_else(|| mentions::resolve(m, &cwd))))
                        .collect()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.activity.as_deref() == Some(reading.as_str()) {
                    this.activity = None;
                }
                let (read, failed): (Vec<_>, Vec<_>) = resolved.iter().partition(|(_, r)| r.is_ok());
                if !read.is_empty() {
                    let names: Vec<String> = read
                        .iter()
                        .map(|(token, r)| format!("{token} ({})", mentions::size_label(r.as_deref().unwrap_or(""))))
                        .collect();
                    this.fold.add_notice(Tone::Info, &format!("Joint au message : {}", names.join(" · ")), false);
                }
                for (token, error) in failed {
                    let error = error.as_ref().err().cloned().unwrap_or_default();
                    this.fold.add_notice(Tone::Warning, &format!("{token} illisible : {error}"), false);
                }
                this.flush(cx);
                blocks.push(json!({"type": "text", "text": mentions::context_block(&resolved)}));
                blocks.extend(message);
                if let Some(entry) = this.outbox.iter_mut().find(|(u, _)| *u == uuid) {
                    entry.1 = Some(Value::Array(blocks));
                }
                this.flush_outbox(cx);
                cx.emit(ChatViewEvent::StatusChanged);
                cx.notify();
            });
        });
        self._tasks.push(task);
    }

    /// `@terminal`'s text, read from the workspace; None for the other mentions.
    fn read_terminal(&self, mention: &mentions::Mention, cx: &App) -> Option<Result<String, String>> {
        let mentions::Mention::Terminal(number) = mention else { return None };
        let Some(terminals) = &self.terminals else { return Some(Err("pas de terminal ici".into())) };
        let list = terminals.list(cx);
        let found = match number {
            Some(n) => list.into_iter().find(|(m, _)| m == n),
            None => list.into_iter().next(),
        };
        let Some((n, label)) = found else {
            return Some(Err(match number {
                Some(n) => format!("pas de terminal n° {n} dans ce projet"),
                None => "aucun terminal ouvert dans ce projet".into(),
            }));
        };
        Some(match terminals.read(n, cx) {
            Some(text) if text.trim().is_empty() => Ok(format!("Terminal « {label} » : rien d’affiché.")),
            Some(text) => Ok(format!("Terminal « {label} », ses dernières lignes :\n\n{text}")),
            None => Err(format!("le terminal « {label} » est fermé")),
        })
    }

    /// Sends the messages at the head of the outbox whose content is ready, in order.
    fn flush_outbox(&mut self, cx: &mut Context<Self>) {
        while self.outbox.front().is_some_and(|(_, content)| content.is_some()) {
            let Some((uuid, Some(content))) = self.outbox.pop_front() else { break };
            self.deliver(uuid, content, cx);
        }
    }

    /// Hands a message to the agent, starting it first if needed.
    fn deliver(&mut self, uuid: String, content: Value, cx: &mut Context<Self>) {
        if !self.kind.is_claude() {
            return self.deliver_acp(uuid, content, cx);
        }
        match &self.process {
            Some(process) if matches!(self.status, Status::Ready | Status::Working) => {
                self.status = Status::Working;
                process.send_user(&uuid, content);
            }
            _ => {
                // Sent once Claude is up.
                self.status = Status::Working;
                self.ensure_started(cx);
                self.status = Status::Starting;
                let task = cx.spawn(async move |this, cx| {
                    loop {
                        let state = this.update(cx, |this, _| (this.status, this.process.clone())).ok();
                        match state {
                            Some((Status::Ready | Status::Working, Some(process))) => {
                                let _ = this.update(cx, |this, cx| {
                                    this.status = Status::Working;
                                    cx.emit(ChatViewEvent::StatusChanged);
                                });
                                process.send_user(&uuid, content);
                                return;
                            }
                            Some((Status::Exited, _)) | None => {
                                let _ = this.update(cx, |this, cx| {
                                    this.notice(Tone::Error, "Message non envoyé : Claude n’a pas pu démarrer.", cx)
                                });
                                return;
                            }
                            _ => cx.background_executor().timer(Duration::from_millis(50)).await,
                        }
                    }
                });
                self._tasks.push(task);
            }
        }
    }

    /// `/model <name>` goes through `set_model`, like the picker, for this conversation only.
    pub(super) fn run_model_command(&mut self, name: String, cx: &mut Context<Self>) {
        let row = self.fold.add_command("model", &name);
        self.flush(cx);
        self.control(json!({"subtype": "set_model", "model": name}), cx, move |this, answer, cx| {
            let text = match answer {
                Ok(answer) => {
                    let active = answer["model"].as_str().map(String::from);
                    let label = this
                        .models
                        .iter()
                        .find(|m| m.value == name)
                        .map(|m| m.display_name.clone())
                        .or(active.clone())
                        .unwrap_or(name.clone());
                    this.model = (name != "default").then(|| name.clone());
                    if active.is_some() {
                        this.active_model = active;
                    }
                    format!("Modèle : {label} (pour cette conversation)")
                }
                Err(error) => match error.strip_prefix("Model '").and_then(|e| e.strip_suffix("' not found")) {
                    Some(unknown) => format!("Modèle inconnu : « {unknown} ». Tape /model pour voir la liste."),
                    None => error,
                },
            };
            this.fold.set_command_output(&row, &text);
            this.flush(cx);
        });
    }

    pub(super) fn answer_permission(&mut self, request_id: &str, mut response: Value, cx: &mut Context<Self>) {
        let Some(permission) = self.permissions.iter().find(|p| p.request_id == request_id) else { return };
        if let Some(tool_use) = &permission.tool_use_id {
            response["toolUseID"] = Value::String(tool_use.clone());
        }
        if request_id.starts_with("acp:") {
            self.answer_acp_permission(request_id, &response, cx);
        } else if let Some(process) = &self.process {
            process.respond(request_id, response);
        }
        self.permissions.retain(|p| p.request_id != request_id);
        self.refusing = None;
        self.plan_feedback = None;
        self.question_picks.retain(|(r, _), _| r != request_id);
        self.question_other.retain(|(r, _), _| r != request_id);
        cx.emit(ChatViewEvent::StatusChanged);
        cx.notify();
    }
}
