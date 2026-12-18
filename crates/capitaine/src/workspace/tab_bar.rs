//! The tab bar: tabs with their state, their right-click menu, and the new tab / split buttons.

use super::*;

impl Workspace {
    pub(super) fn render_tab_bar(&self, project_id: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let order = self.tab_order.get(project_id).cloned().unwrap_or_default();
        let active = self.active_tab.get(project_id).cloned().flatten();
        div()
            .id("tab-bar")
            .flex()
            .flex_shrink_0()
            .h(px(34.))
            .items_end()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::line())
            .child(
                div()
                    .id("tabs")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_end()
                    .overflow_x_scroll()
                    .children(order.iter().filter_map(|tab_id| {
                        let tab = self.tabs.get(tab_id)?;
                        Some(self.render_tab(tab, active.as_deref() == Some(tab_id.as_str()), cx))
                    }))
                    // Right after the last tab, centred on the tabs' height (30 px).
                    .child(
                        icon_button("new-terminal", "plus", "Nouveau terminal")
                            .flex_shrink_0()
                            .ml_1()
                            .mb(px(3.))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.on_new_terminal(&NewTerminal, window, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .h_full()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .child({
                        let agent = AgentSettings::load().agent;
                        icon_button("new-agent", "bot", format!("Nouvel agent {}", agent.label()))
                            .on_click(cx.listener(|this, _, window, cx| this.on_new_agent(&NewAgent, window, cx)))
                    })
                    .child({
                        let entity = cx.entity();
                        let settings = AgentSettings::load();
                        let (chat, agent) = (settings.chat, settings.agent);
                        gpui_kit::component::button::Button::new("agent-view")
                            .ghost()
                            .xsmall()
                            .icon(gpui_kit::component::IconName::ChevronDown)
                            .tooltip("Choisir l'agent, en chat ou en terminal")
                            .dropdown_menu(move |mut menu, _, _| {
                                // Which agent the button starts: Claude, Gemini or Codex.
                                menu = menu.label("Agent");
                                for kind in AgentKind::ALL {
                                    menu = menu.item(
                                        PopupMenuItem::new(kind.label())
                                            .checked(agent == kind)
                                            .on_click(move |_, _, _| AgentSettings::update(|s| s.agent = kind)),
                                    );
                                }
                                menu = menu.separator();
                                let (e1, e2) = (entity.clone(), entity.clone());
                                menu.item(PopupMenuItem::new("Nouvel agent en chat").checked(chat).on_click(
                                    move |_, window, cx| {
                                        AgentSettings::update(|s| s.chat = true);
                                        e1.update(cx, |this, cx| this.new_agent(true, window, cx));
                                    },
                                ))
                                .item(
                                    PopupMenuItem::new("Nouvel agent dans un terminal").checked(!chat).on_click(
                                        move |_, window, cx| {
                                            AgentSettings::update(|s| s.chat = false);
                                            e2.update(cx, |this, cx| this.new_agent(false, window, cx));
                                        },
                                    ),
                                )
                            })
                    })
                    .child(
                        icon_button("split-right", "columns-2", "Diviser à droite")
                            .on_click(cx.listener(|this, _, window, cx| this.split(SplitDirection::Row, window, cx))),
                    )
                    .child(
                        icon_button("split-down", "rows-2", "Diviser en bas").on_click(
                            cx.listener(|this, _, window, cx| this.split(SplitDirection::Column, window, cx)),
                        ),
                    )
                    .child(div().mx_1().h(px(16.)).w(px(1.)).bg(theme::line()))
                    .child({
                        let open = self.right_open;
                        icon_button(
                            "toggle-right",
                            if open { "panel-right-close" } else { "panel-right-open" },
                            if open { "Masquer l’explorateur et Git" } else { "Afficher l’explorateur et Git" },
                        )
                        .when(open, |d| d.text_color(theme::accent()))
                        .on_click(
                            cx.listener(|this, _, window, cx| {
                                this.on_toggle_right_panel(&ToggleRightPanel, window, cx)
                            }),
                        )
                    }),
            )
    }

    pub(super) fn render_tab(&self, tab: &Tab, active: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ids = tab.layout.pane_ids();
        let panes: Vec<&Pane> = ids.iter().filter_map(|id| self.panes.get(id)).collect();
        let title = tab.custom_title.clone().unwrap_or_else(|| match (&tab.diff, &tab.editor) {
            (_, Some(editor)) => {
                let e = editor.read(cx);
                if e.dirty { format!("{} ●", e.name()) } else { e.name() }
            }
            (Some(diff), _) => diff.read(cx).title.clone(),
            _ => {
                panes.iter().find(|p| p.id == tab.active_pane).or(panes.first()).map(|p| p.label()).unwrap_or_default()
            }
        });
        let editor_name = tab.editor.as_ref().map(|e| e.read(cx).name());
        let is_diff = tab.diff.is_some();
        let unread = !active && panes.iter().any(|p| p.unread);
        let agent = panes.iter().filter_map(|p| p.agent.as_ref()).min_by_key(|a| match a.state {
            AgentState::Blocked => 0,
            AgentState::Working => 1,
            _ => 2,
        });
        let tab_id = tab.id.clone();
        let close_id = tab.id.clone();
        let count = ids.len();

        div()
            .id(SharedString::from(format!("tab-{}", tab.id)))
            .group("tab")
            .flex()
            .items_center()
            .gap_1p5()
            .h(px(30.))
            .max_w(px(220.))
            .px_3()
            .border_r_1()
            .border_color(theme::line())
            .rounded_t_md()
            .cursor_pointer()
            .text_size(px(12.))
            .when(active, |this| this.bg(theme::bg()).text_color(theme::fg()))
            .when(!active, |this| this.text_color(theme::muted()).hover(|this| this.text_color(theme::fg())))
            .on_click(cx.listener({
                let title = title.clone();
                move |this, event, window, cx| {
                    this.select_tab(&tab_id, window, cx);
                    if is_double_click(event) {
                        this.start_rename(RenameTarget::Tab(tab_id.clone()), title.clone(), window, cx);
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.request_close_tab(&close_id, window, cx)),
            )
            .context_menu({
                let entity = cx.entity();
                let tab_id = tab.id.clone();
                let is_terminal = tab.editor.is_none() && tab.diff.is_none();
                let file = tab.editor.as_ref().map(|e| e.read(cx).path.clone());
                let project_root = self.projects.get(&tab.project_id).map(|p| std::path::PathBuf::from(&p.path));
                let groups: Vec<(CloseGroup, &'static str, Vec<String>, usize)> = [
                    (CloseGroup::Others, "Fermer les autres"),
                    (CloseGroup::Right, "Fermer les onglets à droite"),
                    (CloseGroup::Files, "Fermer tous les fichiers"),
                    (CloseGroup::All, "Tout fermer"),
                ]
                .into_iter()
                .map(|(group, label)| {
                    let (ids, kept) = self.close_group(&tab.id, group);
                    (group, label, ids, kept)
                })
                .collect();
                let title = title.clone();
                move |menu, _, _| {
                    let (e1, id1) = (entity.clone(), tab_id.clone());
                    let mut menu = menu.item(PopupMenuItem::new("Fermer").on_click(move |_, window, cx| {
                        e1.update(cx, |this, cx| this.request_close_tab(&id1, window, cx))
                    }));
                    for (_, label, ids, kept) in &groups {
                        let (e, ids, keep) = (entity.clone(), ids.clone(), tab_id.clone());
                        let label = if *kept > 0 {
                            format!("{label} (garde {kept} agent{s} actif{s})", s = if *kept > 1 { "s" } else { "" })
                        } else {
                            label.to_string()
                        };
                        menu = menu.item(PopupMenuItem::new(label).disabled(ids.is_empty()).on_click(
                            move |_, window, cx| {
                                e.update(cx, |this, cx| this.close_tabs(ids.clone(), &keep, window, cx))
                            },
                        ));
                    }
                    if is_terminal || file.is_some() {
                        menu = menu.separator();
                    }
                    if is_terminal {
                        let (e, id, title) = (entity.clone(), tab_id.clone(), title.clone());
                        menu = menu.item(PopupMenuItem::new("Renommer").on_click(move |_, window, cx| {
                            e.update(cx, |this, cx| {
                                this.start_rename(RenameTarget::Tab(id.clone()), title.clone(), window, cx)
                            })
                        }));
                    }
                    if let Some(file) = &file {
                        let absolute = file.to_string_lossy().into_owned();
                        menu = menu.item(PopupMenuItem::new("Copier le chemin").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(absolute.clone()))
                        }));
                        if let Some(relative) = project_root
                            .as_ref()
                            .and_then(|root| file.strip_prefix(root).ok())
                            .map(|r| r.to_string_lossy().into_owned())
                        {
                            menu =
                                menu.item(PopupMenuItem::new("Copier le chemin relatif").on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(relative.clone()))
                                }));
                        }
                    }
                    menu
                }
            })
            .child(match (agent, editor_name) {
                (_, Some(name)) => ui::file_icons::file_icon(&name, false, false).size(px(13.)).into_any_element(),
                (Some(agent), None) => status_dot(agent.state, agent.kind).into_any_element(),
                (None, None) => icons::icon(if is_diff {
                    "file-pen"
                } else if panes.iter().any(|p| p.view.is_chat()) {
                    "message-square"
                } else {
                    "square-terminal"
                })
                .size(px(12.))
                .text_color(if active { theme::accent() } else { theme::faint() })
                .into_any_element(),
            })
            .child(match self.rename_field(&RenameTarget::Tab(tab.id.clone()), cx) {
                Some(field) => field,
                None => div().truncate().child(title).into_any_element(),
            })
            .when(count > 1, |this| {
                this.child(div().text_color(theme::faint()).text_size(px(11.)).child(count.to_string()))
            })
            .when(unread, |this| this.child(div().size(px(6.)).rounded_full().bg(theme::accent())))
            .child(
                div()
                    .id(SharedString::from(format!("close-{}", tab.id)))
                    .rounded_sm()
                    .p(px(2.))
                    .invisible()
                    .group_hover("tab", |this| this.visible())
                    .hover(|this| this.bg(theme::line()))
                    .child(icons::icon("close").size(px(11.)).text_color(theme::muted()))
                    .on_click(cx.listener({
                        let id = tab.id.clone();
                        move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.request_close_tab(&id, window, cx);
                        }
                    })),
            )
    }
}
