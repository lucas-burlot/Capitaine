//! Renaming a project, a tab or an agent in place; a single-pane tab and its agent share one name.

use super::*;

impl Workspace {
    pub(super) fn start_rename(
        &mut self,
        target: RenameTarget,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        input.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.finish_rename(true, window, cx),
            _ => {}
        });
        self.renaming = Some(Rename { target, input, _subscription: subscription });
        cx.notify();
    }

    pub(super) fn finish_rename(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.renaming.take() else { return };
        let value = rename.input.read(cx).value().trim().to_string();
        if commit {
            match rename.target {
                RenameTarget::Project(id) => {
                    if let Err(error) = self.projects.rename(&id, &value) {
                        log::error!("renommage du projet : {error:#}");
                    }
                }
                // An empty name gives back the automatic title. A tab holding one pane and its
                // agent in the sidebar are one name: renaming either renames both.
                RenameTarget::Tab(id) => {
                    let name = (!value.is_empty()).then_some(value);
                    match self.single_pane(&id) {
                        Some(pane) => self.name_pane(&pane, name),
                        None => {
                            if let Some(tab) = self.tabs.get_mut(&id) {
                                tab.custom_title = name;
                            }
                        }
                    }
                    self.schedule_save(cx);
                }
                RenameTarget::Agent(pane) => {
                    self.name_pane(&pane, (!value.is_empty()).then_some(value));
                    self.schedule_save(cx);
                }
            }
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// The tab's only pane, when it holds just one (terminal or chat).
    pub(super) fn single_pane(&self, tab_id: &str) -> Option<String> {
        let ids = self.tabs.get(tab_id)?.layout.pane_ids();
        (ids.len() == 1 && self.panes.contains_key(&ids[0])).then(|| ids[0].clone())
    }

    /// Names a pane; its tab, when it holds only that pane, takes the same name.
    pub(super) fn name_pane(&mut self, pane_id: &str, name: Option<String>) {
        let Some(pane) = self.panes.get_mut(pane_id) else { return };
        pane.custom_title = name;
        let tab_id = pane.tab_id.clone();
        if self.single_pane(&tab_id).is_some()
            && let Some(tab) = self.tabs.get_mut(&tab_id)
        {
            tab.custom_title = None;
        }
    }

    pub(super) fn rename_field(&self, target: &RenameTarget, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rename = self.renaming.as_ref().filter(|r| r.target == *target)?;
        Some(
            div()
                .flex_1()
                .min_w_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, window, cx| {
                    this.finish_rename(false, window, cx)
                }))
                .child(Input::new(&rename.input).appearance(false).text_size(px(12.)))
                .into_any_element(),
        )
    }
}
