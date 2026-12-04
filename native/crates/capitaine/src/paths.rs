use anyhow::{Context as _, Result};
use std::path::{Path, PathBuf};

/// The per-user data folder, the same as the Electron app's `userData`:
/// `~/.config/Capitaine`, `~/Library/Application Support/Capitaine` or `%APPDATA%\Capitaine`.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("CAPITAINE_DATA_DIR") {
        return PathBuf::from(dir);
    }
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("Capitaine")
}

pub fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// Write-then-rename, so a crash mid-write never corrupts the file.
pub fn write_atomic(file: &Path, contents: &[u8]) -> Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, contents).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, file).with_context(|| format!("renaming to {}", file.display()))?;
    Ok(())
}

pub fn is_dir(path: &str) -> bool {
    Path::new(path).is_dir()
}

/// `~/…` for paths under the home folder.
pub fn tildify(path: &str) -> String {
    let home = home_dir();
    let home = home.to_string_lossy();
    match path.strip_prefix(home.as_ref()) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_string(),
    }
}
