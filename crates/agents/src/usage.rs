//! Claude subscription usage (5-hour session, weekly, per-model weekly), read with Claude Code's
//! own login. Same endpoint as Claude Code's /usage. The token never leaves this module.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageStatus {
    Ok,
    /// Not logged in to Claude Code.
    NoCredentials,
    /// Claude Code's login needs renewing (run `claude`).
    Expired,
    RateLimited,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub label: String,
    pub used_percent: f64,
    /// Seconds since the epoch.
    pub resets_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub status: UsageStatus,
    pub error: Option<String>,
    pub session: Option<Window>,
    pub weekly: Option<Window>,
    pub weekly_by_model: Vec<Window>,
    pub extra_usage_percent: Option<f64>,
}

impl Usage {
    fn empty(status: UsageStatus, error: Option<String>) -> Self {
        Self { status, error, session: None, weekly: None, weekly_by_model: Vec::new(), extra_usage_percent: None }
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub(crate) struct Credentials {
    token: String,
    /// Epoch ms.
    expires_at: Option<i64>,
}

fn parse_credentials(raw: &str) -> Option<Credentials> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let oauth = &value["claudeAiOauth"];
    let token = oauth["accessToken"].as_str().filter(|t| !t.is_empty())?.to_string();
    Some(Credentials { token, expires_at: oauth["expiresAt"].as_i64() })
}

#[cfg(target_os = "macos")]
fn keychain(service: &str) -> Option<String> {
    let out =
        std::process::Command::new("security").args(["find-generic-password", "-s", service, "-w"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

/// Claude Code's OAuth login: macOS Keychain first, then the credentials file it uses elsewhere.
pub(crate) fn read_credentials() -> Option<Credentials> {
    let dir = std::env::var("CLAUDE_CONFIG_DIR").ok();
    #[cfg(target_os = "macos")]
    {
        const SERVICE: &str = "Claude Code-credentials";
        use sha2::Digest as _;
        // Claude 2.1+ suffixes its Keychain item with a hash of CLAUDE_CONFIG_DIR when that is set.
        let service = match &dir {
            Some(d) => format!("{SERVICE}-{}", &format!("{:x}", sha2::Sha256::digest(d.as_bytes()))[..8]),
            None => SERVICE.to_string(),
        };
        if let Some(found) = keychain(&service)
            .and_then(|r| parse_credentials(&r))
            .or_else(|| dir.as_ref().and_then(|_| keychain(SERVICE)).and_then(|r| parse_credentials(&r)))
        {
            return Some(found);
        }
    }
    let dir = dir.map(std::path::PathBuf::from).unwrap_or_else(|| store::paths::home_dir().join(".claude"));
    parse_credentials(&std::fs::read_to_string(dir.join(".credentials.json")).ok()?)
}

fn reset_time(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_f64().map(|n| if n > 10_000_000_000. { (n / 1000.) as i64 } else { n as i64 }),
        Value::String(s) if !s.is_empty() => s
            .parse::<f64>()
            .ok()
            .map(|n| if n > 10_000_000_000. { (n / 1000.) as i64 } else { n as i64 })
            .or_else(|| parse_rfc3339(s)),
        _ => None,
    }
}

/// `2026-12-04T15:00:00Z` / `+01:00`, to seconds since the epoch.
pub(crate) fn parse_rfc3339(s: &str) -> Option<i64> {
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let (clock, offset) = match time.find(['Z', '+', '-']) {
        Some(at) => (&time[..at], &time[at..]),
        None => (time, "Z"),
    };
    let mut c = clock.split(':');
    let (h, min) = (c.next()?.parse::<i64>().ok()?, c.next()?.parse::<i64>().ok()?);
    let sec = c.next().and_then(|s| s.split('.').next()?.parse::<i64>().ok()).unwrap_or(0);
    // Days from the civil date (Howard Hinnant's algorithm).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let offset_secs = if offset == "Z" || offset.is_empty() {
        0
    } else {
        let sign = if offset.starts_with('-') { -1 } else { 1 };
        let mut o = offset[1..].split(':');
        sign * (o.next()?.parse::<i64>().ok()? * 3600 + o.next().and_then(|m| m.parse::<i64>().ok()).unwrap_or(0) * 60)
    };
    Some(days * 86_400 + h * 3600 + min * 60 + sec - offset_secs)
}

fn window(raw: &Value, label: &str) -> Option<Window> {
    let used = raw["utilization"].as_f64().or_else(|| raw["used_percentage"].as_f64())?;
    Some(Window { label: label.into(), used_percent: used.clamp(0., 100.), resets_at: reset_time(&raw["resets_at"]) })
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn map_usage(data: &Value) -> Usage {
    let mut by_model: Vec<(String, Window)> = Vec::new();
    let mut add = |key: String, w: Window| {
        by_model.retain(|(k, _)| *k != key);
        by_model.push((key, w));
    };
    // Per-model weekly caps come either as `seven_day_<model>` fields or as scoped `limits`.
    if let Some(map) = data.as_object() {
        for (key, value) in map {
            let Some(model) = key.strip_prefix("seven_day_") else { continue };
            if model == "oauth_apps" {
                continue;
            }
            if let Some(w) = window(value, &format!("{} (sem.)", capitalize(model))) {
                add(model.to_lowercase(), w);
            }
        }
    }
    for limit in data["limits"].as_array().into_iter().flatten() {
        let Some(name) = limit["scope"]["model"]["display_name"].as_str().map(str::trim).filter(|n| !n.is_empty())
        else {
            continue;
        };
        if limit["kind"] != "weekly_scoped" {
            continue;
        }
        let raw = serde_json::json!({"used_percentage": limit["percent"], "resets_at": limit["resets_at"]});
        if let Some(w) = window(&raw, &format!("{name} (sem.)")) {
            add(name.to_lowercase(), w);
        }
    }
    let extra = &data["extra_usage"];
    Usage {
        status: UsageStatus::Ok,
        error: None,
        session: window(&data["five_hour"], "Session (5 h)"),
        weekly: window(&data["seven_day"], "Semaine"),
        weekly_by_model: by_model.into_iter().map(|(_, w)| w).collect(),
        extra_usage_percent: (extra["is_enabled"] == true)
            .then(|| extra["utilization"].as_f64())
            .flatten()
            .map(|u| u.clamp(0., 100.)),
    }
}

/// One reading. Blocking: call it from a background task.
pub fn fetch() -> Usage {
    // Screenshots and tests: a JSON file shaped like the API's answer, instead of the network.
    if let Some(fixture) = std::env::var_os("CAPITAINE_USAGE_FIXTURE")
        && let Some(data) = std::fs::read_to_string(fixture).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        return map_usage(&data);
    }
    let Some(credentials) = read_credentials() else { return Usage::empty(UsageStatus::NoCredentials, None) };
    // The access token is only renewed by Claude Code itself; refreshing it here would rotate its login.
    if credentials.expires_at.is_some_and(|e| e < now_ms()) {
        return Usage::empty(UsageStatus::Expired, None);
    }
    let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
    let response = agent
        .get(USAGE_URL)
        .set("Authorization", &format!("Bearer {}", credentials.token))
        .set("anthropic-beta", "oauth-2025-04-20")
        .set("User-Agent", "claude-code/2.1.0")
        .call();
    match response {
        Ok(r) => match r.into_json::<Value>() {
            Ok(data) => map_usage(&data),
            Err(_) => Usage::empty(UsageStatus::Error, Some("Réponse illisible".into())),
        },
        Err(ureq::Error::Status(401 | 403, _)) => Usage::empty(UsageStatus::Expired, None),
        Err(ureq::Error::Status(429, _)) => Usage::empty(UsageStatus::RateLimited, None),
        Err(ureq::Error::Status(code, _)) => Usage::empty(UsageStatus::Error, Some(format!("HTTP {code}"))),
        Err(e) => Usage::empty(UsageStatus::Error, Some(e.to_string())),
    }
}

/// Keeps the last good numbers visible behind a transient failure.
pub fn merge(previous: Option<&Usage>, next: Usage) -> Usage {
    match previous {
        Some(prev) if next.status != UsageStatus::Ok && prev.session.is_some() => {
            Usage { status: next.status, error: next.error, ..prev.clone() }
        }
        _ => next,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_the_api_answer() {
        let data = serde_json::json!({
            "five_hour": {"utilization": 42.5, "resets_at": "2026-12-04T15:00:00Z"},
            "seven_day": {"utilization": 18},
            "seven_day_opus": {"utilization": 7},
            "limits": [{"kind": "weekly_scoped", "percent": 9, "scope": {"model": {"display_name": "Sonnet"}}}],
            "extra_usage": {"is_enabled": false}
        });
        let usage = map_usage(&data);
        assert_eq!(usage.session.as_ref().unwrap().used_percent, 42.5);
        assert_eq!(usage.session.unwrap().resets_at, Some(1_796_396_400));
        assert_eq!(usage.weekly_by_model.len(), 2);
        assert_eq!(usage.extra_usage_percent, None);
        assert_eq!(parse_rfc3339("1970-01-02T00:00:00+01:00"), Some(86_400 - 3600));
    }
}
