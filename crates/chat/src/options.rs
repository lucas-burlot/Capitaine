//! The chat's options: model, permission mode and effort, carried over from a terminal's
//! `claude` command line too.

use super::*;

#[derive(Default)]
pub(super) struct Carried {
    pub(super) model: Option<String>,
    pub(super) permission_mode: Option<String>,
    pub(super) effort: Option<String>,
}

impl ChatView {
    pub(super) fn set_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        AgentSettings::update(|s| s.model = model.clone());
        self.model = model.clone();
        cx.notify();
        if self.process.is_some() {
            self.control(
                json!({"subtype": "set_model", "model": model.unwrap_or_else(|| "default".into())}),
                cx,
                |this, answer, cx| {
                    if let Err(error) = answer {
                        this.notice(Tone::Warning, &format!("Changement de modèle impossible : {error}"), cx);
                    }
                },
            );
        }
    }

    pub(super) fn set_permission_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        let previous = std::mem::replace(&mut self.permission_mode, mode.to_string());
        AgentSettings::update(|s| s.permission_mode = Some(mode.to_string()));
        cx.emit(ChatViewEvent::StatusChanged);
        cx.notify();
        if self.process.is_none() {
            return;
        }
        let mode = mode.to_string();
        self.control(json!({"subtype": "set_permission_mode", "mode": mode}), cx, move |this, answer, cx| {
            let Err(error) = answer else { return };
            // Claude only bypasses permissions when launched that way: relaunch it on the same conversation.
            if mode == "bypassPermissions"
                && (error.contains("dangerously-skip-permissions") || error.contains("bypass_not_launched"))
            {
                if this.status == Status::Working {
                    this.permission_mode = previous;
                    this.notice(
                        Tone::Warning,
                        "Attends la fin du tour pour passer en « Tout autoriser » : Claude doit être relancé.",
                        cx,
                    );
                    return;
                }
                if let Some(p) = this.process.take() {
                    p.stop();
                }
                this.status = Status::New;
                this.ensure_started(cx);
                this.notice(Tone::Info, "Claude relancé en mode « Tout autoriser ».", cx);
                return;
            }
            this.notice(Tone::Warning, &format!("Changement de mode impossible : {error}"), cx);
        });
    }

    pub(super) fn set_effort(&mut self, effort: Option<String>, cx: &mut Context<Self>) {
        AgentSettings::update(|s| s.effort = effort.clone());
        self.effort = effort.clone();
        cx.notify();
        if let (Some(effort), true) = (effort, self.process.is_some()) {
            self.control(
                json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": effort}}),
                cx,
                |this, answer, cx| {
                    if let Err(error) = answer {
                        this.notice(Tone::Warning, &format!("Changement d’effort impossible : {error}"), cx);
                    }
                },
            );
        }
    }
}

/// Model, permission mode and effort carried over from a terminal's `claude` command line.
pub(super) fn carried_options(args: &[String]) -> Carried {
    let mut carried = Carried::default();
    for (i, arg) in args.iter().enumerate() {
        let value = args.get(i + 1).cloned();
        match arg.as_str() {
            "--model" => carried.model = value,
            "--permission-mode" => {
                carried.permission_mode = value.filter(|v| process::PERMISSION_MODES.contains(&v.as_str()))
            }
            "--effort" => carried.effort = value,
            "--dangerously-skip-permissions" => carried.permission_mode = Some("bypassPermissions".into()),
            _ => {}
        }
    }
    carried
}
