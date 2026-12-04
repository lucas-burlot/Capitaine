//! What the end-to-end test and the screenshots tool drive the panel with. Built with the
//! `headless` feature only.

use super::*;

impl GitPanel {
    /// "Merger source dans target ?", as the branch picker opens it (the end-to-end test).
    #[cfg(feature = "headless")]
    pub fn start_merge(&mut self, source: &str, target: &str, cx: &mut Context<Self>) {
        self.open_merge(source.to_string(), target.to_string(), cx);
    }

    /// The confirmation's Merger button.
    #[cfg(feature = "headless")]
    pub fn confirm_merge(&mut self, cx: &mut Context<Self>) {
        self.run_merge(cx);
    }

    /// The follow-up's "Supprimer <branche>" button.
    #[cfg(feature = "headless")]
    pub fn delete_merged_branch(&mut self, cx: &mut Context<Self>) {
        self.delete_merged(cx);
    }

    #[cfg(feature = "headless")]
    /// The merge being confirmed: (commits it brings, can fast-forward), once read.
    pub fn merge_preview(&self) -> Option<Result<MergePreview, String>> {
        self.merge.as_ref()?.preview.clone()
    }

    #[cfg(feature = "headless")]
    /// The last merge, while its follow-up is offered.
    pub fn merged(&self) -> Option<MergeDone> {
        self.merged.clone()
    }

    #[cfg(feature = "headless")]
    pub fn status(&self) -> Option<RepoStatus> {
        self.status.clone()
    }

    #[cfg(feature = "headless")]
    /// The outcome last shown (ok, text).
    pub fn last_message(&self) -> Option<(bool, String)> {
        self.message.clone()
    }

    #[cfg(feature = "headless")]
    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    #[cfg(feature = "headless")]
    /// Opens the diff of the first change listed (the screenshot tool).
    pub fn open_first_change(&mut self, cx: &mut Context<Self>) {
        let Some(status) = self.status.clone() else { return };
        if let Some(change) = status.conflicts.first() {
            return self.open_change(change, Area::Conflict, cx);
        }
        if let Some(change) =
            status.unstaged.iter().find(|c| c.kind != ChangeKind::Untracked).or(status.unstaged.first())
        {
            return self.open_change(change, Area::Unstaged, cx);
        }
        if let Some(change) = status.staged.first() {
            self.open_change(change, Area::Staged, cx);
        }
    }
}
