//! Linux: a .deb update goes in through `pkexec dpkg -i` (the desktop asks for the password), and
//! Capitaine starts again once this process is gone, so the new one reads the session it saved.

use std::path::Path;
use std::process::{Command, Stdio};

/// How installing the package went.
#[derive(Debug, PartialEq, Eq)]
pub enum DebInstall {
    Installed,
    /// The password dialog was dismissed.
    Cancelled,
    Failed(String),
}

/// Installs the package as root, after the desktop's password dialog. Blocks until it's done.
pub fn install_deb(deb: &Path) -> DebInstall {
    let output = match Command::new("pkexec").arg("dpkg").arg("-i").arg(deb).stdin(Stdio::null()).output() {
        Ok(output) => output,
        Err(error) => return DebInstall::Failed(format!("pkexec introuvable ({error})")),
    };
    match output.status.code() {
        Some(0) => DebInstall::Installed,
        // pkexec: 126 when the dialog is dismissed, 127 when authorization is refused.
        Some(126 | 127) => DebInstall::Cancelled,
        _ => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let reason = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("dpkg a échoué").trim();
            DebInstall::Failed(reason.to_string())
        }
    }
}

const RELAUNCH: &str = r#"pid="$1"; exe="$2"
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
exec "$exe"
"#;

/// Starts `exe` once the process `pid` has exited (this one, quitting right after).
pub fn relaunch_after_exit(pid: u32, exe: &Path) -> Result<(), String> {
    Command::new("/bin/sh")
        .arg("-c")
        .arg(RELAUNCH)
        .arg("capitaine-relaunch")
        .arg(pid.to_string())
        .arg(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::relaunch_after_exit;
    use std::time::{Duration, Instant};

    #[test]
    fn relaunches_once_the_process_is_gone() {
        let dir = std::env::temp_dir().join(format!("capitaine-relaunch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("started");
        let exe = dir.join("new-capitaine");
        std::fs::write(&exe, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        // Stands for the app that quits.
        let mut old = std::process::Command::new("sleep").arg("0.6").spawn().unwrap();
        relaunch_after_exit(old.id(), &exe).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!marker.exists(), "relancé avant la fin de l'ancien processus");
        old.wait().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !marker.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(marker.exists(), "pas relancé après la fin de l'ancien processus");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
