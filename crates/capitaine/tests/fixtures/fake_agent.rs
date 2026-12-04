//! Replays the OSC 7501 status sequence Claude Code 2.1.316 emits, to exercise the agent UI without
//! spending tokens: idle, working, two subagents, blocked on a question, done. Run it inside a
//! Capitaine terminal. `FAKE_AGENT_STEP_MS` sets the pace (1500 ms), `FAKE_AGENT_HOLD_MS` how long
//! "done" stays before it exits.

use std::io::Write;
use std::time::Duration;

use base64::Engine as _;

fn out(text: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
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

fn main() {
    let step = ms("FAKE_AGENT_STEP_MS", 1500);
    swallow_input();

    osc("?");
    std::thread::sleep(Duration::from_millis(300));
    title("Claude Code");
    osc("state=idle:app=claude-code");
    out("fake agent: idle\r\n");
    std::thread::sleep(step);

    title("Refactor du parseur");
    osc("state=working:app=claude-code");
    out("fake agent: working\r\n");
    std::thread::sleep(step);

    osc(&format!("state=working:app=claude-code:id=a1:title={}", b64("Explorer le code")));
    osc(&format!("state=working:app=claude-code:id=a2:title={}", b64("Écrire les tests")));
    out("fake agent: 2 subagents\r\n");
    std::thread::sleep(step);

    osc("state=clear:id=a1");
    osc(&format!(
        "state=blocked:app=claude-code:kind=question:msg={}",
        b64("answer: Garder l’ancien format ? (Oui · Non)")
    ));
    out("fake agent: blocked on a question\r\n");
    std::thread::sleep(step * 2);

    osc("state=clear:id=a2");
    osc("state=working:app=claude-code");
    std::thread::sleep(step);
    osc("state=done:app=claude-code");
    out("fake agent: done\r\n");
    std::thread::sleep(ms("FAKE_AGENT_HOLD_MS", step.as_millis() as u64));

    osc("state=clear");
    title("");
}
