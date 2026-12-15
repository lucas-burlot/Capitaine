//! What the Claude quota would have cost at API prices: every reply Claude Code wrote to its
//! transcripts (`<config>/projects/**/*.jsonl`) carries its model and token counts, priced here.
//! Only this machine's Claude Code sessions are counted; claude.ai and other devices use the same
//! quota without leaving a trace here. Claude Code deletes old transcripts (`cleanupPeriodDays`, 30
//! days by default), so the total starts at the oldest one still there.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// API prices, in dollars per million tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Price {
    input: f64,
    output: f64,
    cache_read: f64,
}

impl Price {
    const fn new(input: f64, output: f64, cache_read: f64) -> Self {
        Self { input, output, cache_read }
    }
}

/// Model id (without date or suffix), its display name and its prices. Cache writes cost 1.25×
/// the input price for 5 minutes, 2× for an hour, on every model.
const PRICES: &[(&str, &str, Price)] = &[
    ("claude-fable-5-2", "Fable 5.2", Price::new(8., 40., 0.20)),
    ("claude-mythos-5-2", "Mythos 5.2", Price::new(8., 40., 0.20)),
    ("claude-fable-5-1", "Fable 5.1", Price::new(10., 50., 0.25)),
    ("claude-mythos-5-1", "Mythos 5.1", Price::new(10., 50., 0.25)),
    ("claude-fable-5", "Fable 5", Price::new(10., 50., 1.)),
    ("claude-mythos-5", "Mythos 5", Price::new(10., 50., 1.)),
    ("claude-opus-5-5", "Opus 5.5", Price::new(4., 20., 0.20)),
    ("claude-opus-5", "Opus 5", Price::new(5., 25., 0.50)),
    ("claude-opus-4-8", "Opus 4.8", Price::new(5., 25., 0.50)),
    ("claude-opus-4-7", "Opus 4.7", Price::new(5., 25., 0.50)),
    ("claude-opus-4-6", "Opus 4.6", Price::new(5., 25., 0.50)),
    ("claude-opus-4-5", "Opus 4.5", Price::new(5., 25., 0.50)),
    ("claude-opus-4-1", "Opus 4.1", Price::new(15., 75., 1.50)),
    ("claude-opus-4", "Opus 4", Price::new(15., 75., 1.50)),
    ("claude-sonnet-5-5", "Sonnet 5.5", Price::new(2., 10., 0.10)),
    ("claude-sonnet-5", "Sonnet 5", Price::new(2., 10., 0.20)),
    ("claude-sonnet-4-6", "Sonnet 4.6", Price::new(3., 15., 0.30)),
    ("claude-sonnet-4-5", "Sonnet 4.5", Price::new(3., 15., 0.30)),
    ("claude-sonnet-4", "Sonnet 4", Price::new(3., 15., 0.30)),
    ("claude-3-7-sonnet", "Sonnet 3.7", Price::new(3., 15., 0.30)),
    ("claude-haiku-5-5", "Haiku 5.5", Price::new(0.10, 0.50, 0.01)),
    ("claude-haiku-4-5", "Haiku 4.5", Price::new(1., 5., 0.10)),
    ("claude-3-5-haiku", "Haiku 3.5", Price::new(0.80, 4., 0.08)),
];

/// Above this prompt size, Haiku 5.5 costs five times as much.
const HAIKU_LONG_PROMPT: u64 = 100_000;

/// `claude-opus-5-5-20260101`, `us.anthropic.claude-opus-5-5`, `claude-opus-5-5[1m]` → the price
/// row. A model this table doesn't know yet is priced as the newest of its family.
fn price_of(model: &str) -> Option<(&'static str, Price)> {
    let model = model.to_ascii_lowercase();
    let model = model.find("claude-").map(|at| &model[at..]).unwrap_or(&model);
    let mut id = model.split('[').next().unwrap_or(model);
    if let Some((head, tail)) = id.rsplit_once('-')
        && tail.len() == 8
        && tail.bytes().all(|b| b.is_ascii_digit())
    {
        id = head;
    }
    if let Some((_, name, price)) = PRICES.iter().find(|(known, ..)| *known == id) {
        return Some((name, *price));
    }
    let family = ["fable", "mythos", "opus", "sonnet", "haiku"].into_iter().find(|f| id.contains(f))?;
    PRICES.iter().find(|(known, ..)| known.contains(family)).map(|(_, name, price)| (*name, *price))
}

/// The price of one reply, from the `usage` Claude Code saved with it.
fn reply_cost(model: &str, usage: &Value) -> Option<(&'static str, f64)> {
    let (name, price) = price_of(model)?;
    let n = |key: &str| usage[key].as_u64().unwrap_or(0) as f64;
    let (input, output, read, written) =
        (n("input_tokens"), n("output_tokens"), n("cache_read_input_tokens"), n("cache_creation_input_tokens"));
    let split = &usage["cache_creation"];
    let (written_5m, written_1h) = match split["ephemeral_1h_input_tokens"].as_u64() {
        Some(hour) => (split["ephemeral_5m_input_tokens"].as_u64().unwrap_or(0) as f64, hour as f64),
        None => (written, 0.),
    };
    let mut usd = (input * price.input
        + output * price.output
        + read * price.cache_read
        + written_5m * price.input * 1.25
        + written_1h * price.input * 2.)
        / 1_000_000.;
    if name == "Haiku 5.5" && (input + read + written) as u64 > HAIKU_LONG_PROMPT {
        usd *= 5.;
    }
    // Fast mode costs twice the standard price, on every model that has it.
    if usage["speed"] == "fast" {
        usd *= 2.;
    }
    Some((name, usd))
}

#[derive(Clone, Debug, PartialEq)]
struct Reply {
    /// The API message and request ids, hashed: the same reply is written once per content block,
    /// and again into the transcript of a resumed or forked conversation.
    key: u64,
    /// Seconds since the epoch.
    at: i64,
    model: &'static str,
    usd: f64,
}

fn parse_line(line: &str) -> Option<Reply> {
    // Only Claude's replies carry a price; skip the rest without parsing it.
    if !line.contains("\"usage\"") || !line.contains("\"assistant\"") {
        return None;
    }
    let entry: Value = serde_json::from_str(line).ok()?;
    if entry["type"] != "assistant" {
        return None;
    }
    let message = &entry["message"];
    let (model, usd) = reply_cost(message["model"].as_str()?, &message["usage"])?;
    let at = crate::usage::parse_rfc3339(entry["timestamp"].as_str()?)?;
    let mut hasher = DefaultHasher::new();
    message["id"].as_str().unwrap_or_default().hash(&mut hasher);
    entry["requestId"].as_str().unwrap_or_default().hash(&mut hasher);
    entry["uuid"].as_str().filter(|_| message["id"].is_null()).hash(&mut hasher);
    Some(Reply { key: hasher.finish(), at, model, usd })
}

/// What was read from one transcript, so the next reading only parses what Claude appended.
struct Scanned {
    modified: SystemTime,
    /// Bytes read so far, up to the last complete line.
    offset: u64,
    replies: Vec<Reply>,
}

static SCANNED: Mutex<Option<HashMap<PathBuf, Scanned>>> = Mutex::new(None);

fn transcripts(dir: &Path, since: SystemTime, depth: usize, out: &mut Vec<(PathBuf, SystemTime, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        let path = entry.path();
        if meta.is_dir() {
            if depth > 0 {
                transcripts(&path, since, depth - 1, out);
            }
        } else if path.extension().is_some_and(|e| e == "jsonl")
            && let Ok(modified) = meta.modified()
            && modified >= since
        {
            out.push((path, modified, meta.len()));
        }
    }
}

/// Reads `path` from `offset`, complete lines only. Returns the replies and the new offset.
fn read_from(path: &Path, offset: u64) -> Option<(Vec<Reply>, u64)> {
    let mut file = std::fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let complete = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |at| at + 1);
    let replies = String::from_utf8_lossy(&bytes[..complete]).lines().filter_map(parse_line).collect();
    Some((replies, offset + complete as u64))
}

/// Every reply written since `since` (seconds since the epoch), in the transcripts under `root`.
/// Blocking.
fn replies_since(root: &Path, since: i64) -> Vec<Reply> {
    let since_time = UNIX_EPOCH + std::time::Duration::from_secs(since.max(0) as u64);
    let mut files = Vec::new();
    // projects/<project>/<session>.jsonl, and <session>/subagents/<agent>.jsonl below it.
    transcripts(root, since_time, 4, &mut files);

    let mut guard = SCANNED.lock().unwrap_or_else(|e| e.into_inner());
    let scanned = guard.get_or_insert_with(HashMap::new);
    let mut kept = HashMap::with_capacity(files.len());
    for (path, modified, len) in files {
        let previous = scanned.remove(&path);
        let entry = match previous {
            Some(prev) if prev.modified == modified && prev.offset == len => prev,
            // Appended to: read only the new lines.
            Some(mut prev) if len >= prev.offset => match read_from(&path, prev.offset) {
                Some((more, offset)) => {
                    prev.replies.extend(more);
                    Scanned { modified, offset, replies: prev.replies }
                }
                None => continue,
            },
            _ => match read_from(&path, 0) {
                Some((replies, offset)) => Scanned { modified, offset, replies },
                None => continue,
            },
        };
        kept.insert(path, entry);
    }
    // Transcripts that fell out of the window are forgotten.
    *scanned = kept;

    let mut unique: HashMap<u64, Reply> = HashMap::new();
    for reply in scanned.values().flat_map(|s| &s.replies).filter(|r| r.at >= since) {
        unique.entry(reply.key).or_insert_with(|| reply.clone());
    }
    unique.into_values().collect()
}

/// The price of a window's replies, all models together and model by model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spend {
    pub usd: f64,
    /// Display name and dollars, most expensive first.
    pub by_model: Vec<(String, f64)>,
}

fn spend<'a>(replies: impl Iterator<Item = &'a Reply>) -> Spend {
    let mut by_model: HashMap<&str, f64> = HashMap::new();
    for reply in replies {
        *by_model.entry(reply.model).or_default() += reply.usd;
    }
    let mut by_model: Vec<(String, f64)> = by_model.into_iter().map(|(m, usd)| (m.to_string(), usd)).collect();
    by_model.sort_by(|a, b| b.1.total_cmp(&a.1));
    Spend { usd: by_model.iter().map(|(_, usd)| usd).sum(), by_model }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    /// Since the current 5-hour session started; None when none is running.
    pub session: Option<Spend>,
    pub weekly: Spend,
    /// Every transcript still on disk.
    pub total: Spend,
    /// The oldest reply counted in `total` (seconds since the epoch); None without any.
    pub since: Option<i64>,
}

/// Prices the replies of the current session and week, given when they started (seconds since the
/// epoch), and all of them. Blocking: call it from a background task.
pub fn estimate(session_start: Option<i64>, week_start: i64) -> Estimate {
    estimate_in(&crate::sessions::config_dir().join("projects"), session_start, week_start)
}

fn estimate_in(root: &Path, session_start: Option<i64>, week_start: i64) -> Estimate {
    let replies = replies_since(root, 0);
    Estimate {
        session: session_start.map(|start| spend(replies.iter().filter(|r| r.at >= start))),
        weekly: spend(replies.iter().filter(|r| r.at >= week_start)),
        total: spend(replies.iter()),
        since: replies.iter().map(|r| r.at).min(),
    }
}

/// What the whole window would cost at this pace: `spent` for `used_percent` of it. None below
/// 5 %, where a few replies would swing the projection wildly.
pub fn full_window(spent: f64, used_percent: f64) -> Option<f64> {
    (used_percent >= 5. && spent > 0.).then(|| spent * 100. / used_percent)
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(id: &str, model: &str, at: &str, usage: Value) -> String {
        json!({"type": "assistant", "requestId": format!("req_{id}"), "timestamp": at,
               "message": {"id": id, "model": model, "usage": usage}})
        .to_string()
    }

    #[test]
    fn knows_the_models() {
        assert_eq!(price_of("claude-opus-5-5").unwrap().0, "Opus 5.5");
        assert_eq!(price_of("claude-sonnet-4-5-20250929").unwrap().0, "Sonnet 4.5");
        assert_eq!(price_of("us.anthropic.claude-opus-4-1-20250805").unwrap().0, "Opus 4.1");
        assert_eq!(price_of("claude-opus-5-5[1m]").unwrap().0, "Opus 5.5");
        assert_eq!(price_of("claude-opus-5").unwrap().0, "Opus 5");
        // A newer release falls back on the newest price of its family.
        assert_eq!(price_of("claude-sonnet-6").unwrap().0, "Sonnet 5.5");
        assert_eq!(price_of("<synthetic>"), None);
    }

    #[test]
    fn prices_a_reply() {
        let usage = json!({
            "input_tokens": 1_000_000, "output_tokens": 1_000_000, "cache_read_input_tokens": 1_000_000,
            "cache_creation_input_tokens": 2_000_000,
            "cache_creation": {"ephemeral_5m_input_tokens": 1_000_000, "ephemeral_1h_input_tokens": 1_000_000}
        });
        // 4 + 20 + 0.2 + 5 + 8
        let (_, usd) = reply_cost("claude-opus-5-5", &usage).unwrap();
        assert!((usd - 37.2).abs() < 1e-9);
        let fast = json!({"output_tokens": 1_000_000, "speed": "fast"});
        assert!((reply_cost("claude-opus-5-5", &fast).unwrap().1 - 40.).abs() < 1e-9);
        // Without the split, every cache write is a 5-minute one.
        let old = json!({"cache_creation_input_tokens": 1_000_000});
        assert!((reply_cost("claude-sonnet-4-5", &old).unwrap().1 - 3.75).abs() < 1e-9);
        let long = json!({"input_tokens": 200_000});
        assert!((reply_cost("claude-haiku-5-5", &long).unwrap().1 - 0.1).abs() < 1e-9);
    }

    #[test]
    fn counts_each_reply_once_and_reads_appended_lines() {
        let root = std::env::temp_dir().join(format!("capitaine-cost-{}", std::process::id()));
        let project = root.join("-home-me-project");
        std::fs::create_dir_all(project.join("abc/subagents")).unwrap();
        let usage = json!({"output_tokens": 1_000_000});
        let a = line("m1", "claude-opus-5-5", "2026-12-15T10:00:00Z", usage.clone());
        let old = line("m0", "claude-opus-5-5", "2026-12-01T10:00:00Z", usage.clone());
        // The same reply twice (one line per content block), and copied into a resumed session.
        let session = project.join("abc.jsonl");
        std::fs::write(&session, format!("{old}\n{a}\n{a}\n{{\"type\":\"user\"}}\n")).unwrap();
        std::fs::write(project.join("def.jsonl"), format!("{a}\n")).unwrap();
        let sub = line("m2", "claude-haiku-5-5", "2026-12-15T11:00:00Z", json!({"output_tokens": 1_000_000}));
        std::fs::write(project.join("abc/subagents/agent-1.jsonl"), format!("{sub}\n")).unwrap();

        let week = parse_rfc3339("2026-12-10T00:00:00Z");
        let session_start = parse_rfc3339("2026-12-15T10:30:00Z");
        let e = estimate_in(&root, session_start, week.unwrap());
        assert!((e.weekly.usd - 20.5).abs() < 1e-9, "{e:?}");
        assert_eq!(e.weekly.by_model[0].0, "Opus 5.5");
        assert!((e.session.as_ref().unwrap().usd - 0.5).abs() < 1e-9);
        // The total counts the reply older than the week too.
        assert!((e.total.usd - 40.5).abs() < 1e-9, "{e:?}");
        assert_eq!(e.since, parse_rfc3339("2026-12-01T10:00:00Z"));

        // Claude appends a reply, the last line still half written.
        let b = line("m3", "claude-opus-5-5", "2026-12-15T12:00:00Z", usage);
        let mut text = std::fs::read_to_string(&session).unwrap();
        text.push_str(&format!("{b}\n{{\"type\":\"assis"));
        std::fs::write(&session, text).unwrap();
        let e = estimate_in(&root, session_start, week.unwrap());
        assert!((e.weekly.usd - 40.5).abs() < 1e-9, "{e:?}");

        assert_eq!(full_window(10., 40.), Some(25.));
        assert_eq!(full_window(10., 2.), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    use crate::usage::parse_rfc3339;
}
