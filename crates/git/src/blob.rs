//! The two sides of a diff: a file as it is in the working tree, the index, HEAD or a stash.

use super::*;

/// Where one side of a diff comes from. Paths are repo-relative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Side {
    Worktree(String),
    Head(String),
    Index(String),
    /// A stash's base, its changes, or its untracked files.
    Stash {
        reference: String,
        part: StashPart,
        path: String,
    },
    /// An AI conflict resolution, held in memory until accepted.
    Text(String),
    /// Nothing (a file that is new or deleted on that side).
    Empty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StashPart {
    Base,
    Changes,
    Untracked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blob {
    Text(String),
    Missing,
    Binary,
}

pub(crate) fn blob_of(bytes: &[u8]) -> Blob {
    if bytes.len() > MAX_BLOB_BYTES || bytes[..bytes.len().min(8000)].contains(&0) {
        return Blob::Binary;
    }
    Blob::Text(String::from_utf8_lossy(bytes).into_owned())
}

pub fn read_side(repo_root: &str, side: &Side) -> Blob {
    let (rev, path) = match side {
        Side::Text(text) => return Blob::Text(text.clone()),
        Side::Empty => return Blob::Missing,
        Side::Worktree(path) => {
            let Ok(abs) = inside_repo(repo_root, path) else { return Blob::Missing };
            return match std::fs::read(abs) {
                Ok(bytes) => blob_of(&bytes),
                Err(_) => Blob::Missing,
            };
        }
        Side::Head(path) => ("HEAD".to_string(), path),
        Side::Index(path) => (String::new(), path),
        Side::Stash { reference, part, path } => {
            if !valid_stash_ref(reference) {
                return Blob::Missing;
            }
            let rev = match part {
                StashPart::Base => format!("{reference}^1"),
                StashPart::Changes => reference.clone(),
                StashPart::Untracked => format!("{reference}^3"),
            };
            (rev, path)
        }
    };
    // The path is part of a single "<rev>:<path>" argument, never an option.
    let spec = format!("{rev}:{path}");
    let mut command = Command::new("git");
    command.args(["-c", "core.quotepath=false", "show", &spec]).current_dir(repo_root).envs(NON_INTERACTIVE_ENV);
    match command.output() {
        Ok(o) if o.status.success() => blob_of(&o.stdout),
        _ => Blob::Missing,
    }
}
