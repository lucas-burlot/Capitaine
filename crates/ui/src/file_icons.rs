//! File and folder icons: Material Icon Theme (MIT), from `assets/file-icons` with the name →
//! icon mapping of `assets/file-icons.json`, embedded in the binary.

use std::collections::HashMap;
use std::sync::OnceLock;

use gpui_kit::*;

#[derive(rust_embed::RustEmbed)]
#[folder = "../../assets/file-icons"]
#[include = "*.svg"]
pub struct FileIconAssets;

const MANIFEST: &str = include_str!("../../../assets/file-icons.json");

#[derive(serde::Deserialize)]
struct Manifest {
    file: String,
    folder: String,
    #[serde(rename = "folderOpen")]
    folder_open: String,
    ext: HashMap<String, String>,
    names: HashMap<String, String>,
    folders: HashMap<String, (String, String)>,
}

fn manifest() -> &'static Manifest {
    static MANIFEST_DATA: OnceLock<Manifest> = OnceLock::new();
    MANIFEST_DATA.get_or_init(|| serde_json::from_str(MANIFEST).expect("file-icons.json"))
}

/// Exact file name first, then the longest extension (`foo.d.ts`: `d.ts` before `ts`).
pub fn file_icon_id(name: &str) -> &'static str {
    let m = manifest();
    let lower = name.to_lowercase();
    if let Some(id) = m.names.get(&lower) {
        return id;
    }
    let mut at = lower.find('.');
    while let Some(dot) = at {
        if let Some(id) = m.ext.get(&lower[dot + 1..]) {
            return id;
        }
        at = lower[dot + 1..].find('.').map(|i| i + dot + 1);
    }
    &m.file
}

/// Folder icon by its own name.
pub fn folder_icon_id(name: &str, open: bool) -> &'static str {
    let m = manifest();
    match m.folders.get(&name.to_lowercase()) {
        Some((closed, opened)) => {
            if open {
                opened
            } else {
                closed
            }
        }
        None => {
            if open {
                &m.folder_open
            } else {
                &m.folder
            }
        }
    }
}

pub fn file_icon(name: &str, is_dir: bool, open: bool) -> Img {
    let id = if is_dir { folder_icon_id(name, open) } else { file_icon_id(name) };
    img(SharedString::from(format!("file-icons/{id}.svg"))).size(px(16.)).flex_shrink_0()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's own `test` macro would shadow Rust's.
    use super::{FileIconAssets, file_icon_id, folder_icon_id};

    #[test]
    fn maps_names() {
        assert_eq!(file_icon_id("main.rs"), "rust");
        assert_eq!(file_icon_id("Cargo.toml"), file_icon_id("cargo.toml"));
        assert!(FileIconAssets::get(&format!("{}.svg", file_icon_id("index.ts"))).is_some());
        assert!(FileIconAssets::get(&format!("{}.svg", folder_icon_id("src", true))).is_some());
    }
}
