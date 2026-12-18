//! System notifications when an agent waits on you or has finished, unless you're looking at it,
//! and when a scheduled task starts one.
//! A click on one brings the window forward on that agent (where the system reports clicks: Linux
//! and the BSDs; elsewhere the click just brings the app forward).

use agents::status::{self as agent_status, AgentSession, AgentState};

/// `clicked` receives the pane's id when the notification is clicked.
pub fn agent_changed(label: &str, agent: &AgentSession, pane_id: &str, clicked: async_channel::Sender<String>) {
    let name = agent_status::display_name(&agent.app);
    let body = match agent.state {
        AgentState::Blocked => {
            let state = agent_status::state_label(agent.state, agent.kind);
            match agent.msg.as_deref().map(agent_status::message_text) {
                Some(msg) if !msg.is_empty() => format!("{state} : {msg}"),
                _ => state.to_string(),
            }
        }
        AgentState::Done => "A terminé.".to_string(),
        _ => return,
    };
    let summary = format!("{name} · {label}");
    let pane_id = pane_id.to_string();
    std::thread::spawn(move || {
        let mut notification = notify_rust::Notification::new();
        notification.appname("Capitaine").summary(&summary).body(&body);
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            // "default": the notification's body itself, clicked.
            notification.action("default", "Ouvrir");
            if let Ok(handle) = notification.show() {
                handle.wait_for_action(|action| {
                    if action == "default" {
                        let _ = clicked.send_blocking(pane_id.clone());
                    }
                });
            }
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            let _ = (&clicked, &pane_id);
            let _ = notification.show();
        }
    });
}

/// A scheduled task started its agent, in the background. `clicked` receives the pane's id when
/// the notification is clicked.
pub fn scheduled_started(task: &str, project: &str, pane_id: &str, clicked: async_channel::Sender<String>) {
    let summary = format!("Tâche planifiée · {task}");
    let body = format!("L'agent est parti dans {project}.");
    let pane_id = pane_id.to_string();
    std::thread::spawn(move || {
        let mut notification = notify_rust::Notification::new();
        notification.appname("Capitaine").summary(&summary).body(&body);
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            notification.action("default", "Ouvrir");
            if let Ok(handle) = notification.show() {
                handle.wait_for_action(|action| {
                    if action == "default" {
                        let _ = clicked.send_blocking(pane_id.clone());
                    }
                });
            }
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            let _ = (&clicked, &pane_id);
            let _ = notification.show();
        }
    });
}
