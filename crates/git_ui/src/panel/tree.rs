//! The changes as a tree of folders, the way the panel can list them.

use super::*;

/// Changes grouped by folder: folders first, then files, each sorted by name. Folders holding a
/// single folder are merged into one row (`src/renderer/src`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Node {
    Folder { name: String, path: String, children: Vec<Node>, changes: Vec<Change> },
    File(Change),
}

#[derive(Default)]
struct Dir {
    dirs: std::collections::BTreeMap<String, Dir>,
    files: Vec<Change>,
}

pub(super) fn build_tree(changes: &[Change]) -> Vec<Node> {
    let mut root = Dir::default();
    for change in changes {
        let mut parts: Vec<&str> = change.path.split('/').collect();
        parts.pop();
        let mut dir = &mut root;
        for part in parts {
            dir = dir.dirs.entry(part.to_string()).or_default();
        }
        dir.files.push(change.clone());
    }
    convert(root, "")
}

fn convert(dir: Dir, prefix: &str) -> Vec<Node> {
    let mut nodes = Vec::new();
    for (segment, mut sub) in dir.dirs {
        let mut name = segment.clone();
        let mut path = if prefix.is_empty() { segment } else { format!("{prefix}/{segment}") };
        while sub.files.is_empty() && sub.dirs.len() == 1 {
            let (next_segment, next) = sub.dirs.pop_first().expect("one folder");
            name = format!("{name}/{next_segment}");
            path = format!("{path}/{next_segment}");
            sub = next;
        }
        let children = convert(sub, &path);
        let changes = children
            .iter()
            .flat_map(|c| match c {
                Node::File(change) => vec![change.clone()],
                Node::Folder { changes, .. } => changes.clone(),
            })
            .collect();
        nodes.push(Node::Folder { name, path, children, changes });
    }
    let mut files = dir.files;
    files.sort_by_key(|c| split_path(&c.path).0.to_lowercase());
    nodes.extend(files.into_iter().map(Node::File));
    nodes
}

pub(super) fn folder_paths(nodes: &[Node]) -> Vec<String> {
    nodes
        .iter()
        .flat_map(|n| match n {
            Node::Folder { path, children, .. } => {
                std::iter::once(path.clone()).chain(folder_paths(children)).collect()
            }
            Node::File(_) => Vec::new(),
        })
        .collect()
}

pub(super) fn area_key(area: Area) -> &'static str {
    match area {
        Area::Conflict => "c",
        Area::Staged => "s",
        Area::Unstaged => "u",
    }
}

#[cfg(test)]
mod tests {
    use super::{Node, build_tree, folder_paths};
    use git::{Change, ChangeKind};

    fn change(path: &str) -> Change {
        Change {
            path: path.into(),
            orig_path: None,
            kind: ChangeKind::Modified,
            added: None,
            removed: None,
            conflict_code: None,
        }
    }

    #[test]
    fn groups_changes_by_folder() {
        let tree = build_tree(&[
            change("src/renderer/src/a.ts"),
            change("src/renderer/src/b.ts"),
            change("README.md"),
            change("src/main/x.ts"),
        ]);
        let Node::Folder { name, children, changes, .. } = &tree[0] else { panic!("folder first") };
        assert_eq!((name.as_str(), changes.len()), ("src", 3));
        // `renderer` holds only `src`: one row.
        assert!(
            matches!(&children[1], Node::Folder { name, path, .. } if name == "renderer/src" && path == "src/renderer/src")
        );
        assert!(matches!(&tree[1], Node::File(c) if c.path == "README.md"));
        assert_eq!(folder_paths(&tree), vec!["src", "src/main", "src/renderer/src"]);
    }
}
