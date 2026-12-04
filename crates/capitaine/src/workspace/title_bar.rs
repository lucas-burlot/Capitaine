//! The title bar's ⋯ button: the app menus, where there is no menu bar.

use super::*;

impl Workspace {
    /// The title bar's ⋯ button: the app menus (see `actions::menus`), as one popup.
    pub(super) fn render_app_menu(&self) -> impl IntoElement {
        let focus = self.focus.clone();
        gpui_kit::component::button::Button::new("app-menu")
            .ghost()
            .xsmall()
            .icon(gpui_kit::component::IconName::Ellipsis)
            .tooltip("Menu")
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.action_context(focus.clone());
                for (i, group) in menus().into_iter().enumerate() {
                    if i > 0 {
                        menu = menu.separator();
                    }
                    for item in group.items {
                        match item {
                            gpui_kit::MenuItem::Action { name, action, .. } => menu = menu.menu(name, action),
                            gpui_kit::MenuItem::Separator => menu = menu.separator(),
                            _ => {}
                        }
                    }
                }
                menu.separator()
                    .item(PopupMenuItem::new(format!("Capitaine {}", crate::updater::current_version())).disabled(true))
            })
    }
}
