//! The title bar's ⋯ button: the app menus, where there is no menu bar.

//! The bar at the top of the window: the app's name, the search, and the pages (Skills, Docker,
//! Paramètres).

use super::*;

impl Workspace {
    pub(super) fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let running = match (&self.docker_page, self.active_project()) {
            (Some((p, _)), Some(project)) => p.read(cx).running_for(&project.path),
            _ => 0,
        };
        let open = self.sidebar_open;
        let palette_keys = if cfg!(target_os = "macos") { "⌘ K" } else { "Ctrl K" };
        let page_button =
            |id: &'static str, icon: &'static str, label: &'static str, page: Page, cx: &mut Context<Self>| {
                let active = self.page == Some(page);
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .h(px(30.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .when(active, |d| d.bg(theme::raised()).text_color(theme::fg()))
                    .when(!active, |d| {
                        d.text_color(theme::muted()).hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
                    })
                    .child(icons::icon(icon).size(px(15.)).text_color(if active {
                        theme::accent()
                    } else {
                        theme::muted()
                    }))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| this.toggle_page(page, window, cx)))
            };
        TitleBar::new().h(px(48.)).bg(theme::panel()).border_color(theme::line()).child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .gap_4()
                .pr_2()
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(10.))
                        .w(if open { self.sidebar_width - px(24.) } else { px(200.) })
                        .child(
                            div()
                                .id("go-home")
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx)))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(px(26.))
                                        .rounded(px(8.))
                                        .bg(theme::tint(theme::working(), 0.32))
                                        .child(icons::logo().size(px(17.))),
                                )
                                .child(div().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).child("Capitaine")),
                        )
                        .child(div().flex_1())
                        .child(
                            icon_button(
                                "toggle-sidebar",
                                "panel-left",
                                if open { "Masquer la barre latérale" } else { "Afficher la barre latérale" },
                            )
                            .when(!open, |d| d.text_color(theme::accent()))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.on_toggle_sidebar(&ToggleSidebar, window, cx)),
                            ),
                        ),
                )
                .child(
                    div().flex().flex_1().justify_center().child(
                        div()
                            .id("open-palette")
                            .flex()
                            .flex_1()
                            .max_w(px(460.))
                            .items_center()
                            .gap(px(9.))
                            .h(px(30.))
                            .px(px(10.))
                            .rounded(px(8.))
                            .bg(theme::surface())
                            .border_1()
                            .border_color(theme::line())
                            .cursor_pointer()
                            .text_size(px(13.))
                            .text_color(theme::muted())
                            .hover(|d| d.bg(theme::panel_2()))
                            .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx)))
                            .child(icons::icon("search").size(px(15.)))
                            .child(div().flex_1().truncate().child("Rechercher un fichier, un agent, une action"))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(theme::line())
                                    .font_family(theme::mono_family())
                                    .text_size(px(11.))
                                    .child(palette_keys),
                            ),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(2.))
                        .child(page_button("page-claude", "sparkles", "Skills", Page::ClaudeConfig, cx))
                        .child(page_button("page-docker", "container", "Docker", Page::Docker, cx).when(
                            running > 0,
                            |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .rounded_full()
                                        .bg(theme::tint(theme::done(), 0.16))
                                        .text_size(px(11.))
                                        .text_color(theme::done())
                                        .child(running.to_string()),
                                )
                            },
                        ))
                        .child(
                            icon_button("open-settings", "settings-2", "Paramètres")
                                .size(px(30.))
                                .rounded(px(8.))
                                .when(self.page == Some(Page::Settings), |d| {
                                    d.bg(theme::raised()).text_color(theme::accent())
                                })
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.toggle_page(Page::Settings, window, cx)),
                                ),
                        )
                        // Linux and Windows have no menu bar: the app's menus are behind ⋯.
                        .when(!cfg!(target_os = "macos"), |this| this.child(self.render_app_menu())),
                ),
        )
    }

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
