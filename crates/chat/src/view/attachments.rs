//! Images: pasted, dropped or picked for the next message, and shown in the conversation.

use super::*;

impl ChatView {
    /// Images from the clipboard join the next message; true when the paste was one.
    pub(crate) fn paste_images(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let mut found = Vec::new();
        let mut refused = 0;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => match images::from_bytes(image.format, image.bytes.clone()) {
                    Some(a) => found.push(a),
                    None => refused += 1,
                },
                ClipboardEntry::ExternalPaths(paths) => {
                    for path in paths.paths().iter().filter(|p| images::format_of_path(p).is_some()) {
                        match images::from_path(path) {
                            Some(a) => found.push(a),
                            None => refused += 1,
                        }
                    }
                }
                _ => {}
            }
        }
        if refused > 0 {
            self.notice(
                Tone::Warning,
                &format!("{refused} image(s) ignorée(s) : PNG, JPEG, GIF ou WebP de 5 Mo au plus."),
                cx,
            );
        }
        if found.is_empty() {
            return refused > 0;
        }
        self.attach(found, cx);
        true
    }

    pub(crate) fn pick_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Joindre".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                let found: Vec<_> = paths.iter().filter_map(|p| images::from_path(p)).collect();
                let refused = paths.len() - found.len();
                this.attach(found, cx);
                if refused > 0 {
                    this.notice(
                        Tone::Warning,
                        &format!("{refused} fichier(s) ignoré(s) : PNG, JPEG, GIF ou WebP de 5 Mo au plus."),
                        cx,
                    );
                }
                this.focus(window, cx);
            });
        })
        .detach();
    }

    /// Thumbnails waiting in the composer, each with a button to take it out.
    pub(crate) fn render_attachments(&self, cx: &mut Context<Self>) -> Div {
        div().flex().flex_wrap().gap_1p5().px_2().pt_2().children(self.attachments.iter().enumerate().map(
            |(i, (_, image))| {
                div()
                    .relative()
                    .group("attachment")
                    .size(px(56.))
                    .overflow_hidden()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::line())
                    .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                    .child(
                        div()
                            .id(SharedString::from(format!("attachment-remove-{i}")))
                            .absolute()
                            .top(px(2.))
                            .right(px(2.))
                            .rounded_sm()
                            .p(px(1.))
                            .bg(theme::bg().opacity(0.8))
                            .cursor_pointer()
                            .invisible()
                            .group_hover("attachment", |d| d.visible())
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new("Retirer").build(window, cx)
                            })
                            .child(icons::icon("close").size(px(11.)).text_color(theme::fg()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if i < this.attachments.len() {
                                    this.attachments.remove(i);
                                }
                                cx.notify();
                            })),
                    )
            },
        ))
    }

    /// A message's images; a click shows one full size.
    pub(crate) fn render_images(&mut self, row_id: &str, sent: &[ChatImage], cx: &mut Context<Self>) -> Div {
        let drawn = self
            .drawn_images
            .entry(row_id.to_string())
            .or_insert_with(|| sent.iter().filter_map(images::drawable).collect())
            .clone();
        let others = sent.len().saturating_sub(drawn.len());
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap_1p5()
            .mb_1()
            .children(drawn.into_iter().enumerate().map(|(i, image)| {
                div()
                    .id(SharedString::from(format!("{row_id}:image-{i}")))
                    .size(px(80.))
                    .overflow_hidden()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::line())
                    .cursor_pointer()
                    .hover(|d| d.border_color(theme::accent().opacity(0.6)))
                    .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.lightbox = Some(image.clone());
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))
            }))
            .when(others > 0, |d| {
                d.child(div().text_size(px(11.)).text_color(theme::faint()).child(format!(
                    "{others} image{} non affichable{}",
                    plural_s(others),
                    plural_s(others)
                )))
            })
    }

    pub(crate) fn render_lightbox(&self, image: Arc<Image>, cx: &mut Context<Self>) -> impl IntoElement {
        deferred(
            div()
                .id("lightbox")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p_8()
                .bg(gpui_kit::black().opacity(0.8))
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.lightbox = None;
                    cx.notify();
                }))
                .child(img(image).max_w_full().max_h_full().object_fit(ObjectFit::Contain))
                .child(
                    div()
                        .absolute()
                        .top_3()
                        .right_4()
                        .text_size(px(12.))
                        .text_color(theme::muted())
                        .child("Échap ou clic pour fermer"),
                ),
        )
        .with_priority(1)
    }
}

pub(crate) fn plural_s(n: usize) -> &'static str {
    if n > 1 { "s" } else { "" }
}
