//! The right panel's Plan: for the chat in front, Claude's plan (its last todo list), the files it
//! changed, the points the conversation can go back to, and how it asks before acting.

use super::*;
use chat::digest::TodoStatus;
use store::settings::mode_label;
use ui::widgets::{ButtonTone, button};

impl Workspace {
    /// The chat of the shown tab's active pane, with its pane id.
    pub(super) fn front_chat(&self) -> Option<(String, Entity<ChatView>)> {
        if self.page.is_some() {
            return None;
        }
        let pane = self.current_tab().and_then(|t| self.panes.get(&t.active_pane))?;
        match &pane.view {
            PaneView::Chat(chat) => Some((pane.id.clone(), chat.clone())),
            PaneView::Terminal(_) => None,
        }
    }

    pub(super) fn render_plan(
        &self,
        (pane_id, chat): (String, Entity<ChatView>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let digest = chat.update(cx, |chat, cx| chat.digest(cx));
        let cwd = chat.read(cx).cwd.clone();
        let total = digest.todos.len();
        let done = digest.todos_done();
        let project = self.panes.get(&pane_id).map(|p| p.project_id.clone());

        let plan = section("Plan de Claude")
            .when(total > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(div().flex().items_baseline().child(div().flex_1()).child(
                            div().text_size(px(12.5)).text_color(theme::muted()).child(format!("{done} sur {total}")),
                        ))
                        .child(home::progress(done as f32 / total as f32, theme::accent()))
                        .child(div().flex().flex_col().gap_2().children(digest.todos.iter().enumerate().map(
                            |(i, todo)| {
                                let (state, color, weight) = match todo.status {
                                    TodoStatus::Completed => (AgentState::Done, theme::muted(), FontWeight::NORMAL),
                                    TodoStatus::InProgress => (AgentState::Working, theme::fg(), FontWeight::MEDIUM),
                                    TodoStatus::Pending => (AgentState::Idle, theme::fg(), FontWeight::NORMAL),
                                };
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(10.))
                                    .text_size(px(13.5))
                                    .text_color(color)
                                    .font_weight(weight)
                                    .child(div().mt(px(4.)).child(sidebar::status_glyph(
                                        &format!("todo-{pane_id}-{i}"),
                                        state,
                                        None,
                                    )))
                                    .child(div().flex_1().min_w_0().child(match (&todo.status, &todo.active_form) {
                                        (TodoStatus::InProgress, Some(active)) => active.clone(),
                                        _ => todo.content.clone(),
                                    }))
                            },
                        ))),
                )
            })
            .when(total == 0, |d| d.child(note("Claude n’a pas encore fait de plan pour cette tâche.")));

        let edits = section("Modifications de cet agent")
            .when(digest.edits.is_empty(), |d| d.child(note("Aucun fichier modifié.")))
            .children(digest.edits.iter().enumerate().map(|(i, edit)| {
                let path = std::path::Path::new(&cwd).join(&edit.path);
                let (name, dir) = match edit.path.rsplit_once('/') {
                    Some((dir, name)) => (name.to_string(), dir.to_string()),
                    None => (edit.path.clone(), String::new()),
                };
                let project = project.clone();
                div()
                    .id(SharedString::from(format!("plan-edit-{i}")))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(26.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::panel_2()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(project) = &project {
                            this.open_file(project, path.clone(), window, cx);
                        }
                    }))
                    .child(ui::file_icons::file_icon(&name, false, false).size(px(16.)))
                    .child(div().flex_shrink_0().child(name))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::mono_family())
                            .text_size(px(11.))
                            .text_color(theme::faint())
                            .child(dir),
                    )
                    .child(home::diff_counts(edit.added, edit.removed))
            }))
            .when(!digest.edits.is_empty(), |d| {
                let pane = pane_id.clone();
                d.child(button("plan-review", "Relire dans Git", ButtonTone::Primary).mt_2().justify_center().on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.review_agent = Some(pane.clone());
                        this.open_review(window, cx);
                    }),
                ))
            });

        let checkpoints = section("Points de retour")
            .when(digest.checkpoints.is_empty(), |d| {
                d.child(note("Chacun de tes messages devient un point où revenir."))
            })
            .children(digest.checkpoints.iter().rev().take(8).map(|point| {
                let (chat, uuid) = (chat.clone(), point.uuid.clone());
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).child(point.text.clone()))
                    .child(
                        div()
                            .id(SharedString::from(format!("rewind-{}", point.uuid)))
                            .flex_shrink_0()
                            .px(px(9.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(12.5))
                            .text_color(theme::muted())
                            .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "Ramène la conversation et les fichiers juste avant ce message",
                                )
                                .build(window, cx)
                            })
                            .child("Revenir ici")
                            .on_click(move |_, _, cx| chat.update(cx, |chat, cx| chat.rewind_to(&uuid, cx))),
                    )
            }));

        let permissions = section("Autorisations")
            .child(
                div()
                    .text_size(px(13.))
                    .child(format!("Mode : {}", mode_label(&digest.permission_mode).to_lowercase())),
            )
            .when_some(digest.model.clone(), |d, model| {
                d.child(div().text_size(px(13.)).text_color(theme::muted()).child(format!("Modèle : {model}")))
            });

        div()
            .id("plan")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(24.))
            .px(px(16.))
            .py(px(18.))
            .child(plan)
            .child(edits)
            .child(checkpoints)
            .child(permissions)
            .into_any_element()
    }
}

fn section(title: &'static str) -> Div {
    div().flex().flex_col().gap(px(8.)).child(
        div()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::muted())
            .child(title.to_uppercase()),
    )
}

fn note(text: &'static str) -> impl IntoElement {
    div().text_size(px(13.)).text_color(theme::muted()).child(text)
}
