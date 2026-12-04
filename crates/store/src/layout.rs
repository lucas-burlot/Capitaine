//! Split layout of a tab: a tree whose leaves are panes. Pure functions only.
//! Serialized as `{type: "pane", id}` / `{type: "split", …}`, the format sessions have always used.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDirection {
    /// Side by side.
    Row,
    /// Stacked.
    Column,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum LayoutNode {
    Pane { id: String },
    Split { direction: SplitDirection, children: Vec<LayoutNode>, sizes: Vec<f32> },
}

pub const MIN_PANE_FRACTION: f32 = 0.08;

pub fn pane(id: impl Into<String>) -> LayoutNode {
    LayoutNode::Pane { id: id.into() }
}

impl LayoutNode {
    pub fn pane_ids(&self) -> Vec<String> {
        match self {
            LayoutNode::Pane { id } => vec![id.clone()],
            LayoutNode::Split { children, .. } => children.iter().flat_map(|c| c.pane_ids()).collect(),
        }
    }

    pub fn contains(&self, pane_id: &str) -> bool {
        match self {
            LayoutNode::Pane { id } => id == pane_id,
            LayoutNode::Split { children, .. } => children.iter().any(|c| c.contains(pane_id)),
        }
    }

    /// Splits `target`, putting `new_id` after it (right for `Row`, below for `Column`).
    pub fn split(&self, target: &str, new_id: &str, direction: SplitDirection) -> LayoutNode {
        match self {
            LayoutNode::Pane { id } if id == target => {
                LayoutNode::Split { direction, children: vec![self.clone(), pane(new_id)], sizes: vec![0.5, 0.5] }
            }
            LayoutNode::Pane { .. } => self.clone(),
            LayoutNode::Split { direction: dir, children, sizes } => {
                let index = children.iter().position(|c| matches!(c, LayoutNode::Pane { id } if id == target));
                if let (Some(index), true) = (index, *dir == direction) {
                    // Same direction: become a sibling and share the target's space instead of nesting.
                    let half = sizes[index] / 2.0;
                    let mut children = children.clone();
                    let mut sizes = sizes.clone();
                    children.insert(index + 1, pane(new_id));
                    sizes[index] = half;
                    sizes.insert(index + 1, half);
                    return LayoutNode::Split { direction: *dir, children, sizes };
                }
                LayoutNode::Split {
                    direction: *dir,
                    children: children.iter().map(|c| c.split(target, new_id, direction)).collect(),
                    sizes: sizes.clone(),
                }
            }
        }
    }

    /// Removes a pane; None when nothing is left. Single-child splits collapse.
    pub fn remove(&self, pane_id: &str) -> Option<LayoutNode> {
        match self {
            LayoutNode::Pane { id } => (id != pane_id).then(|| self.clone()),
            LayoutNode::Split { direction, children, sizes } => {
                let kept: Vec<(LayoutNode, f32)> = children
                    .iter()
                    .zip(sizes)
                    .filter_map(|(child, size)| child.remove(pane_id).map(|c| (c, *size)))
                    .collect();
                match kept.len() {
                    0 => None,
                    1 => Some(kept.into_iter().next().unwrap().0),
                    _ => {
                        let total: f32 = kept.iter().map(|(_, s)| s).sum();
                        let (children, sizes) = kept.into_iter().map(|(c, s)| (c, s / total)).unzip();
                        Some(LayoutNode::Split { direction: *direction, children, sizes })
                    }
                }
            }
        }
    }

    /// Sets the sizes of the split at `path` (child indexes from the root).
    pub fn resize(&mut self, path: &[usize], new_sizes: Vec<f32>) {
        let LayoutNode::Split { children, sizes, .. } = self else { return };
        match path.split_first() {
            None => *sizes = new_sizes,
            Some((head, rest)) => {
                if let Some(child) = children.get_mut(*head) {
                    child.resize(rest, new_sizes);
                }
            }
        }
    }

    /// Checks a layout read from disk; None when it can't be used.
    pub fn sanitized(self) -> Option<LayoutNode> {
        match self {
            LayoutNode::Pane { .. } => Some(self),
            LayoutNode::Split { direction, children, sizes } => {
                if children.len() < 2 || children.len() != sizes.len() || sizes.iter().any(|s| s.is_nan() || *s <= 0.0)
                {
                    return None;
                }
                let children: Option<Vec<_>> = children.into_iter().map(|c| c.sanitized()).collect();
                let total: f32 = sizes.iter().sum();
                Some(LayoutNode::Split {
                    direction,
                    children: children?,
                    sizes: sizes.iter().map(|s| s / total).collect(),
                })
            }
        }
    }
}

/// New sizes after dragging divider `index` to `fraction` (0..1 across the split).
pub fn drag_sizes(sizes: &[f32], index: usize, fraction: f32) -> Vec<f32> {
    let before: f32 = sizes[..index].iter().sum();
    let pair = sizes[index] + sizes[index + 1];
    let first = (fraction - before).max(MIN_PANE_FRACTION).min(pair - MIN_PANE_FRACTION);
    let mut next = sizes.to_vec();
    next[index] = first;
    next[index + 1] = pair - first;
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_removes() {
        let root = pane("a").split("a", "b", SplitDirection::Row);
        assert_eq!(root.pane_ids(), ["a", "b"]);
        // Same direction: a sibling, not a nested split.
        let root = root.split("b", "c", SplitDirection::Row);
        let LayoutNode::Split { children, sizes, .. } = &root else { panic!() };
        assert_eq!(children.len(), 3);
        assert_eq!(sizes, &[0.5, 0.25, 0.25]);
        let root = root.split("a", "d", SplitDirection::Column);
        assert_eq!(root.pane_ids(), ["a", "d", "b", "c"]);
        let root = root.remove("d").unwrap().remove("b").unwrap();
        let LayoutNode::Split { sizes, .. } = &root else { panic!() };
        assert!((sizes[0] - 2.0 / 3.0).abs() < 1e-6);
        assert_eq!(root.remove("a").unwrap().remove("c"), None);
    }

    #[test]
    fn reads_the_saved_format() {
        let json = r#"{"type":"split","direction":"row","children":[{"type":"pane","id":"a"},{"type":"pane","id":"b"}],"sizes":[1,3]}"#;
        let node: LayoutNode = serde_json::from_str(json).unwrap();
        let node = node.sanitized().unwrap();
        let LayoutNode::Split { sizes, .. } = &node else { panic!() };
        assert_eq!(sizes, &[0.25, 0.75]);
        assert_eq!(serde_json::to_value(pane("x")).unwrap(), serde_json::json!({"type": "pane", "id": "x"}));
    }

    #[test]
    fn drags_dividers_within_bounds() {
        assert_eq!(drag_sizes(&[0.5, 0.5], 0, 0.7), vec![0.7, 0.3]);
        let clamped = drag_sizes(&[0.5, 0.5], 0, 1.0);
        assert!((clamped[1] - MIN_PANE_FRACTION).abs() < 1e-6);
    }
}
