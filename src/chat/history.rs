//! Reads a saved conversation back for the chat. Claude appends every record of a session to
//! `<config>/projects/<folder>/<id>.jsonl`, linked by `parentUuid`; after a rewind or an edit the
//! file holds several branches, so only the chain ending at the latest record is kept.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

// Past this, older messages stay in the file but aren't drawn.
const MAX_RECORDS: usize = 4000;

pub struct History {
    pub records: Vec<Value>,
    pub truncated: bool,
}

fn transcript_path(session_id: &str) -> Option<std::path::PathBuf> {
    if !crate::agents::sessions::is_session_id(session_id) {
        return None;
    }
    let dir = crate::agents::sessions::config_dir().join("projects");
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path().join(format!("{session_id}.jsonl"))).find(|p| p.exists())
}

pub fn read(session_id: &str) -> History {
    let Some(file) = transcript_path(session_id) else { return History { records: Vec::new(), truncated: false } };
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut by_uuid: HashMap<String, Value> = HashMap::new();
    let mut leaf: Option<String> = None;
    for line in text.lines() {
        let Ok(record) = serde_json::from_str::<Value>(line) else { continue };
        let Some(uuid) = record["uuid"].as_str().map(String::from) else { continue };
        if record["isSidechain"] == true {
            continue;
        }
        leaf = Some(uuid.clone());
        by_uuid.insert(uuid, record);
    }
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = leaf;
    while let Some(uuid) = cursor {
        if !seen.insert(uuid.clone()) {
            break;
        }
        let Some(record) = by_uuid.remove(&uuid) else { break };
        cursor = record["parentUuid"].as_str().or(record["logicalParentUuid"].as_str()).map(String::from);
        chain.push(record);
    }
    chain.reverse();
    let mut records: Vec<Value> = chain.into_iter().filter(is_shown).collect();
    let truncated = records.len() > MAX_RECORDS;
    if truncated {
        records.drain(..records.len() - MAX_RECORDS);
    }
    History { records, truncated }
}

fn is_shown(record: &Value) -> bool {
    let kind = record["type"].as_str().unwrap_or_default();
    // Prompts typed while Claude was busy are stored as queued-command attachments.
    if kind == "attachment" {
        return record["attachment"]["type"] == "queued_command" && record["attachment"]["commandMode"] == "prompt";
    }
    if !["user", "assistant", "system"].contains(&kind) || record["isMeta"] == true {
        return false;
    }
    // Compaction marks, and what local commands (/model, /usage…) printed.
    if kind == "system" {
        return record["subtype"] == "compact_boundary" || record["subtype"] == "local_command";
    }
    // Injected context (compaction summaries, synthetic notes) isn't part of what was said.
    if kind == "user" && (record["isSynthetic"] == true || record["isCompactSummary"] == true) {
        return record["message"]["content"].as_array().is_some_and(|c| c.iter().any(|b| b["type"] == "tool_result"));
    }
    true
}
