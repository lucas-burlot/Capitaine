//! Replays the OSC 7501 status sequence Claude Code 2.1.316 emits, to exercise the agent UI without
//! spending tokens: idle, working, two subagents, blocked on a question, done. Run it inside a
//! Capitaine terminal. `FAKE_AGENT_STEP_MS` sets the pace (1500 ms), `FAKE_AGENT_HOLD_MS` how long
//! "done" stays before it exits. For the README's demo: `FAKE_AGENT_SUBAGENTS` (titles split by
//! `|`), `FAKE_AGENT_QUESTION`, `FAKE_AGENT_STOP=subagents` or `=question` to stay there, and
//! `FAKE_AGENT_SCREEN=<file>` for what it prints (instead of its step lines), `FAKE_AGENT_TITLE`.

use std::io::Write;
use std::time::Duration;

use base64::Engine as _;

fn out(text: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}

/// A step line, unless a screen of its own was given.
fn log(text: &str) {
    if std::env::var_os("FAKE_AGENT_SCREEN").is_none() {
        out(text);
    }
}

fn osc(body: &str) {
    out(&format!("\x1b]7501;{body}\x07"));
}

fn title(text: &str) {
    out(&format!("\x1b]0;{text}\x07"));
}

fn b64(text: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(text)
}

fn ms(var: &str, default: u64) -> Duration {
    Duration::from_millis(std::env::var(var).ok().and_then(|v| v.parse().ok()).unwrap_or(default))
}

/// The terminal answers the `OSC 7501 ; ?` probe on stdin: read without echo, so it never shows.
#[cfg(unix)]
fn swallow_input() {
    // SAFETY: plain termios calls on our own stdin; a failure leaves the terminal as it was.
    unsafe {
        let mut term: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(0, &mut term) == 0 {
            term.c_lflag &= !(libc::ECHO | libc::ICANON);
            libc::tcsetattr(0, libc::TCSANOW, &term);
        }
    }
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
    });
}

#[cfg(not(unix))]
fn swallow_input() {}

fn text(var: &str, default: &str) -> String {
    std::env::var(var).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.into())
}

fn main() {
    let step = ms("FAKE_AGENT_STEP_MS", 1500);
    let subagents = text("FAKE_AGENT_SUBAGENTS", "Explorer le code|Écrire les tests");
    let (first, second) = subagents.split_once('|').unwrap_or((&subagents, "Écrire les tests"));
    let question = text("FAKE_AGENT_QUESTION", "Garder l’ancien format ? (Oui · Non)");
    swallow_input();

    osc("?");
    std::thread::sleep(Duration::from_millis(300));
    title("Claude Code");
    osc("state=idle:app=claude-code");
    if let Some(screen) = std::env::var_os("FAKE_AGENT_SCREEN").and_then(|p| std::fs::read_to_string(p).ok()) {
        out(&screen.replace('\n', "\r\n"));
    }
    log("fake agent: idle\r\n");
    std::thread::sleep(step);

    title(&text("FAKE_AGENT_TITLE", "Refactor du parseur"));
    osc("state=working:app=claude-code");
    log("fake agent: working\r\n");
    std::thread::sleep(step);

    osc(&format!("state=working:app=claude-code:id=a1:title={}", b64(first)));
    osc(&format!("state=working:app=claude-code:id=a2:title={}", b64(second)));
    log("fake agent: 2 subagents\r\n");
    if text("FAKE_AGENT_STOP", "") == "subagents" {
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    std::thread::sleep(step);

    osc("state=clear:id=a1");
    osc(&format!("state=blocked:app=claude-code:kind=question:msg={}", b64(&format!("answer: {question}"))));
    log("fake agent: blocked on a question\r\n");
    if text("FAKE_AGENT_STOP", "") == "question" {
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    std::thread::sleep(step * 2);

    osc("state=clear:id=a2");
    osc("state=working:app=claude-code");
    std::thread::sleep(step);
    osc("state=done:app=claude-code");
    log("fake agent: done\r\n");
    std::thread::sleep(ms("FAKE_AGENT_HOLD_MS", step.as_millis() as u64));

    osc("state=clear");
    title("");
}
