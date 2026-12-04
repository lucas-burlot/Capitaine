//! System notifications when an agent waits on you or has finished, unless you're looking at it.

use crate::agent_status::{self, AgentSession, AgentState};

pub fn agent_changed(label: &str, agent: &AgentSession) {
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
    std::thread::spawn(move || {
        let _ = notify_rust::Notification::new().appname("Capitaine").summary(&summary).body(&body).show();
    });
}
