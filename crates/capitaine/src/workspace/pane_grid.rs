//! A tab's panes laid out in splits, with their dividers and headers.

use super::*;

impl Workspace {
    pub(super) fn render_layout(
        &self,
        tab: &Tab,
        node: &LayoutNode,
        path: Vec<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            LayoutNode::Pane { id } => self.render_pane(tab, id, cx).into_any_element(),
            LayoutNode::Split { direction, children, sizes } => {
                let row = *direction == SplitDirection::Row;
                let key = (tab.id.clone(), path.clone());
                let bounds_store = self.split_bounds.clone();
                let mut container =
                    div().relative().flex().size_full().when(row, |d| d.flex_row()).when(!row, |d| d.flex_col()).child(
                        canvas(move |bounds, _, _| bounds_store.borrow_mut().insert(key, bounds), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    );
                for (i, (child, size)) in children.iter().zip(sizes).enumerate() {
                    if i > 0 {
                        let (tab_id, p, dir) = (tab.id.clone(), path.clone(), *direction);
                        let store = self.split_bounds.clone();
                        container = container.child(
                            div()
                                .id(SharedString::from(format!("divider-{}-{:?}-{i}", tab.id, path)))
                                .flex_shrink_0()
                                .bg(theme::line())
                                .when(row, |d| d.w(px(1.)).h_full().cursor(CursorStyle::ResizeLeftRight))
                                .when(!row, |d| d.h(px(1.)).w_full().cursor(CursorStyle::ResizeUpDown))
                                .hover(|d| d.bg(theme::accent()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let Some(split_bounds) =
                                            store.borrow().get(&(tab_id.clone(), p.clone())).copied()
                                        else {
                                            return;
                                        };
                                        this.divider_drag = Some(DividerDrag {
                                            tab_id: tab_id.clone(),
                                            path: p.clone(),
                                            index: i - 1,
                                            direction: dir,
                                            split_bounds,
                                        });
                                        cx.stop_propagation();
                                    }),
                                ),
                        );
                    }
                    let mut child_path = path.clone();
                    child_path.push(i);
                    let element = self.render_layout(tab, child, child_path, cx);
                    let cell = div()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .flex_basis(relative(*size))
                        .flex_grow(1.)
                        .flex_shrink(1.)
                        .child(element);
                    container = container.child(cell);
                }
                container.into_any_element()
            }
        }
    }

    pub(super) fn render_pane(&self, tab: &Tab, pane_id: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Some(pane) = self.panes.get(pane_id) else { return div().into_any_element() };
        if let PaneView::Chat(chat) = &pane.view {
            chat.update(cx, |chat, cx| chat.shown(cx));
        }
        let split = tab.layout.pane_ids().len() > 1;
        let focused = tab.active_pane == pane_id;
        let id = pane_id.to_string();
        let close = pane_id.to_string();
        div()
            .flex()
            .flex_col()
            .size_full()
            .when(split, |this| {
                this.child(
                    div()
                        .id(SharedString::from(format!("pane-header-{pane_id}")))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .h(px(24.))
                        .px_2()
                        .border_b_1()
                        .text_size(px(11.))
                        .when(focused, |d| {
                            d.border_color(theme::accent().opacity(0.5)).bg(theme::panel_2()).text_color(theme::fg())
                        })
                        .when(!focused, |d| d.border_color(theme::line()).bg(theme::panel()).text_color(theme::faint()))
                        .on_click(cx.listener(move |this, _, window, cx| this.focus_pane(&id, window, cx)))
                        .child(match &pane.agent {
                            Some(agent) => status_dot(agent.state, agent.kind).into_any_element(),
                            None => icons::icon(if pane.view.is_chat() { "message-square" } else { "square-terminal" })
                                .size(px(11.))
                                .into_any_element(),
                        })
                        .child(div().flex_1().min_w_0().truncate().child(pane.label()))
                        .when(pane.unread && !focused, |d| {
                            d.child(div().size(px(6.)).rounded_full().bg(theme::accent()))
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("pane-close-{pane_id}")))
                                .rounded_sm()
                                .p(px(2.))
                                .hover(|d| d.bg(theme::line()))
                                .child(icons::icon("close").size(px(11.)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_pane(&close, window, cx);
                                })),
                        ),
                )
            })
            .child(div().flex_1().min_h_0().child(pane.view.element()))
            .when_some(pane.exit_code, |this, code| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .px_3()
                        .py_1()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .border_t_1()
                        .border_color(theme::line())
                        .child(format!("Processus terminé avec le code {code}")),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let has_project = self.active_project.is_some();
        div()
            .flex()
            .flex_col()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .text_color(theme::muted())
            .child(
                div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child("Capitaine"),
            )
            .child(div().text_size(px(13.)).child(if has_project {
                "Lance un agent Claude ou ouvre un terminal."
            } else {
                "Ajoute un projet pour commencer."
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(has_project, |this| {
                        this.child(
                            large_button("empty-agent", "bot", "Nouvel agent", true)
                                .on_click(cx.listener(|this, _, window, cx| this.on_new_agent(&NewAgent, window, cx))),
                        )
                        .child(
                            large_button("empty-terminal", "square-terminal", "Nouveau terminal", false).on_click(
                                cx.listener(|this, _, window, cx| this.on_new_terminal(&NewTerminal, window, cx)),
                            ),
                        )
                    })
                    .when(!has_project, |this| {
                        this.child(
                            large_button("empty-project", "folder-plus", "Ajouter un projet", true)
                                .on_click(cx.listener(|this, _, window, cx| this.add_project(&AddProject, window, cx))),
                        )
                    }),
            )
    }
}

pub(super) fn node_at<'a>(node: &'a LayoutNode, path: &[usize]) -> Option<&'a LayoutNode> {
    let mut cursor = node;
    for index in path {
        let LayoutNode::Split { children, .. } = cursor else { return None };
        cursor = children.get(*index)?;
    }
    Some(cursor)
}
