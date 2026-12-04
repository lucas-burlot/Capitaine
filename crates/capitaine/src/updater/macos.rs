//! macOS: an update replaces the app in place, as the Electron app's did. The downloaded disk image
//! is mounted out of sight, the new bundle copied next to the running one and checked; on
//! "Redémarrer", a small script waits for Capitaine to quit, swaps the bundles and reopens it.
//! Anything that fails falls back to opening the disk image (the installer) instead.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The `.app` this copy runs from, when it runs from one (not `cargo run`).
pub fn running_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    // …/Capitaine.app/Contents/MacOS/capitaine
    let bundle = exe.parent()?.parent()?.parent()?;
    (bundle.extension()? == "app").then(|| bundle.to_path_buf())
}

/// Where the new bundle waits, beside the running one: on the same volume, so the swap is a rename.
pub fn staged_path(bundle: &Path) -> Option<PathBuf> {
    let name = bundle.file_stem()?.to_string_lossy();
    Some(bundle.parent()?.join(format!(".{name}-update.app")))
}

fn run(command: &mut Command) -> Result<(), String> {
    run_with_input(command, b"")
}

/// Runs a command to the end with `input` on its standard input; its error output is the error.
fn run_with_input(command: &mut Command, input: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if output.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&output.stderr).trim().to_string()) }
}

/// Copies the app out of the disk image next to `bundle`, and returns where it went.
pub fn stage(dmg: &Path, bundle: &Path) -> Result<PathBuf, String> {
    let staged = staged_path(bundle).ok_or("chemin de l’app inattendu")?;
    let mount = dmg.with_extension("mount");
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::create_dir_all(&mount);
    // Our disk images carry the licence, which `hdiutil` asks to accept: the answer goes on its input.
    run_with_input(
        Command::new("hdiutil")
            .arg("attach")
            .args(["-nobrowse", "-readonly", "-noautoopen", "-mountpoint"])
            .arg(&mount)
            .arg(dmg),
        b"Y\n",
    )?;
    let copied = (|| {
        let app = std::fs::read_dir(&mount)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|e| e == "app"))
            .ok_or("pas d’app dans l’image disque")?;
        run(Command::new("ditto").arg(&app).arg(&staged))
    })();
    let _ = run(Command::new("hdiutil").arg("detach").arg(&mount).arg("-quiet"));
    let _ = std::fs::remove_dir(&mount);
    copied?;
    // A truncated or altered copy never replaces a working app.
    if let Err(error) = run(Command::new("codesign").args(["--verify", "--deep", "--strict"]).arg(&staged)) {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(format!("signature invalide : {error}"));
    }
    Ok(staged)
}

/// Waits for this process to end, puts `staged` in place of `bundle` and opens it. If the swap fails,
/// the old app comes back and opens, with the disk image beside it.
const SWAP: &str = r#"
pid="$1"; new="$2"; app="$3"; dmg="$4"
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
old="$app.old-$$"
if mv "$app" "$old"; then
  if mv "$new" "$app"; then
    rm -rf "$old"
    open "$app"
    exit 0
  fi
  mv "$old" "$app"
fi
open "$app"
open "$dmg"
"#;

/// Starts the swap, which goes on once the app has quit.
pub fn swap_after_exit(staged: &Path, bundle: &Path, dmg: &Path) -> Result<(), String> {
    Command::new("/bin/sh")
        .arg("-c")
        .arg(SWAP)
        .arg("capitaine-update")
        .arg(std::process::id().to_string())
        .arg(staged)
        .arg(bundle)
        .arg(dmg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn stages_beside_the_bundle() {
        assert_eq!(
            staged_path(Path::new("/Applications/Capitaine.app")),
            Some(PathBuf::from("/Applications/.Capitaine-update.app"))
        );
    }

    /// The whole path on fake bundles: a disk image holding "v2", staged then swapped for "v1"
    /// once the waiting process (a `sleep` standing in for Capitaine) is gone.
    #[test]
    fn stages_from_a_disk_image_and_swaps_after_exit() {
        let dir = std::env::temp_dir().join(format!("capitaine-update-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A real bundle (Info.plist, a Mach-O to run), signed ad hoc like Capitaine; its version in a resource.
        let fake_app = |root: &Path, version: &str| {
            let contents = root.join("Fake.app/Contents");
            std::fs::create_dir_all(contents.join("MacOS")).unwrap();
            std::fs::create_dir_all(contents.join("Resources")).unwrap();
            std::fs::write(
                contents.join("Info.plist"),
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
                 <key>CFBundleExecutable</key><string>fake</string>\
                 <key>CFBundleIdentifier</key><string>dev.capitaine.fake</string></dict></plist>\n",
            )
            .unwrap();
            std::fs::copy("/usr/bin/true", contents.join("MacOS/fake")).unwrap();
            std::fs::write(contents.join("Resources/version"), version).unwrap();
            run(Command::new("codesign").args(["--sign", "-", "--force"]).arg(root.join("Fake.app"))).unwrap();
        };
        let (installed, image) = (dir.join("Applications"), dir.join("image"));
        fake_app(&installed, "v1");
        fake_app(&image, "v2");
        let dmg = dir.join("Fake.dmg");
        run(Command::new("hdiutil").args(["create", "-quiet", "-fs", "HFS+", "-srcfolder"]).arg(&image).arg(&dmg))
            .unwrap();

        let bundle = installed.join("Fake.app");
        let staged = stage(&dmg, &bundle).unwrap();
        assert_eq!(std::fs::read_to_string(staged.join("Contents/Resources/version")).unwrap(), "v2");

        // The swap waits on a pid: give it one that ends shortly, as the app would.
        let mut stand_in = Command::new("sleep").arg("1").spawn().unwrap();
        let mut swap = Command::new("/bin/sh")
            .arg("-c")
            .arg(SWAP.replace("open ", "true "))
            .arg("test")
            .arg(stand_in.id().to_string())
            .arg(&staged)
            .arg(&bundle)
            .arg(&dmg)
            .spawn()
            .unwrap();
        let read = || std::fs::read_to_string(bundle.join("Contents/Resources/version")).unwrap_or_default();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(read(), "v1", "the app is still running: nothing moves");
        stand_in.wait().unwrap();
        assert!(swap.wait().unwrap().success());
        assert_eq!(read(), "v2");
        assert!(!staged.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A released disk image (licence included), when `CAPITAINE_TEST_DMG` names one:
    /// `gh release download vX.Y.Z -p 'Capitaine-mac-arm64.dmg'`.
    #[test]
    fn stages_a_released_disk_image() {
        let Some(dmg) = std::env::var_os("CAPITAINE_TEST_DMG").map(PathBuf::from) else { return };
        let dir = std::env::temp_dir().join(format!("capitaine-release-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let local = dir.join("Capitaine.dmg");
        std::fs::copy(&dmg, &local).unwrap();
        let staged = stage(&local, &dir.join("Capitaine.app")).unwrap();
        assert!(staged.join("Contents/MacOS/capitaine").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
