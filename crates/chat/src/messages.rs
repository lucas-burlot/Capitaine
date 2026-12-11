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
            && let Some(model) =
                text.strip_prefix("/model ").map(str::trim).filter(|m| !m.is_empty() && !m.contains(' '))
            && self.status != Status::Working
        {
            return self.run_model_command(model.to_string(), cx);
        }
        let uuid = uuid::Uuid::new_v4().to_string();
        // Images first, then one text block: Claude reads slash commands from the last text block.
        let mut blocks: Vec<Value> = images.iter().map(ChatImage::block).collect();
        if !text.trim().is_empty() {
            blocks.push(json!({"type": "text", "text": text}));
        }
        self.fold.add_user(text, images, &uuid);
        self.flush(cx);
        self.set_title_from(text, cx);
        self.idle_seen = false;
        self.unseen_done = false;
        if self.status == Status::Ready {
            self.status = Status::Working;
        }
        let content = Value::Array(blocks);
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
        cx.emit(ChatViewEvent::StatusChanged);
        cx.notify();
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
        if let Some(process) = &self.process {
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
