//! The app's buttons, the same everywhere: in bars (icon buttons), on cards (buttons), in panels
//! (pills and small icon buttons), keyboard hints; and what the pages over the tabs are made of
//! (header, icon tiles, section labels, badges, empty states).

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::{icons, theme};

fn tooltip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
}

/// An icon with a tooltip, in the window's bars (title bar, tab bar, sidebar header).
pub fn icon_button(id: impl Into<ElementId>, icon: &'static str, tip: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded_md()
        .cursor_pointer()
        .text_color(theme::muted())
        .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
        .tooltip(tooltip(tip.into()))
        .child(icons::icon(icon).size(px(15.)))
}

/// A smaller icon button, on a panel's rows and headers (it shows on rows that are hovered too).
pub fn small_icon_button(id: impl Into<ElementId>, icon: &'static str, tip: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded_sm()
        .cursor_pointer()
        .text_color(theme::muted())
        .hover(|d| d.bg(theme::line()).text_color(theme::fg()))
        .tooltip(tooltip(tip.into()))
        .child(icons::icon(icon).size(px(13.)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonTone {
    /// The action the card expects (filled with the accent).
    Primary,
    Secondary,
    /// Refusing, deleting (red text).
    Danger,
}

/// A labelled button, on cards and prompts.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, tone: ButtonTone) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .px_2p5()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .map(|d| match tone {
            ButtonTone::Primary => d.bg(theme::accent()).text_color(theme::bg()).hover(|d| d.bg(theme::accent_hover())),
            ButtonTone::Danger => d
                .border_1()
                .border_color(theme::line())
                .text_color(theme::danger_text())
                .hover(|d| d.bg(theme::danger().opacity(0.1))),
            ButtonTone::Secondary => {
                d.border_1().border_color(theme::line()).text_color(theme::fg()).hover(|d| d.bg(theme::panel_2()))
            }
        })
        .child(label.into())
}

/// A compact button in a panel: tinted with the accent when it's the one to press.
pub fn pill(id: impl Into<ElementId>, label: impl Into<SharedString>, accent: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(3.))
        .rounded_md()
        .cursor_pointer()
        .text_size(px(12.))
        .map(|d| {
            if accent {
                d.bg(theme::accent().opacity(0.15))
                    .text_color(theme::accent())
                    .hover(|d| d.bg(theme::accent().opacity(0.25)))
            } else {
                d.text_color(theme::muted()).hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
            }
        })
        .child(label.into())
}

/// A large button with an icon, where the window is empty ("Nouvel agent", "Ajouter un projet").
pub fn large_button(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .text_size(px(13.))
        .when(primary, |d| d.bg(theme::accent()).text_color(theme::bg()).hover(|d| d.bg(theme::accent_hover())))
        .when(!primary, |d| d.bg(theme::panel_2()).text_color(theme::fg()).hover(|d| d.bg(theme::line())))
        .child(icons::icon(icon).size(px(14.)))
        .child(label.into())
}

/// A key to press, beside a button's label ("Entrée", "Échap").
pub fn kbd(text: &'static str, on_accent: bool) -> Div {
    div()
        .rounded_sm()
        .px_1()
        .text_size(px(11.))
        .map(|d| {
            if on_accent { d.bg(theme::bg().opacity(0.15)) } else { d.bg(theme::panel_2()).text_color(theme::faint()) }
        })
        .child(text)
}

/// An icon on a tinted square: a page's header, a card's kind, an empty state.
pub fn icon_tile(icon: &'static str, color: Hsla, size: f32) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(size * 0.28))
        .bg(color.opacity(0.12))
        .border_1()
        .border_color(color.opacity(0.22))
        .child(icons::icon(icon).size(px((size * 0.46).round())).text_color(color))
}

/// The top of a page over the tabs (Paramètres, Skills et agents, Docker): its icon, title and what it
/// shows. Children added to it go on the right.
pub fn page_header(icon: &'static str, title: &'static str, subtitle: impl Into<SharedString>) -> Div {
    div().flex().flex_shrink_0().items_center().gap_4().child(icon_tile(icon, theme::accent(), 40.)).child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(title))
            .child(div().text_size(px(13.)).text_color(theme::muted()).child(subtitle.into())),
    )
}

/// A page's content: centered, no wider than reads well.
pub fn page_column(max_width: f32) -> Div {
    div().flex().flex_col().w_full().max_w(px(max_width)).mx_auto()
}

/// The small capitals above a group of rows or cards, with how many there are.
pub fn section_label(label: &str, count: Option<usize>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::muted())
        .child(label.to_uppercase())
        .when_some(count, |d, n| {
            d.child(
                div()
                    .px_1p5()
                    .rounded_full()
                    .bg(theme::panel_2())
                    .text_size(px(10.))
                    .text_color(theme::faint())
                    .child(n.to_string()),
            )
        })
}

/// A short tinted label: a scope, a state, a health.
pub fn badge(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .flex_shrink_0()
        .px_1p5()
        .py(px(1.))
        .rounded_sm()
        .bg(color.opacity(0.13))
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(text.into())
}

/// What a page shows when it has nothing to list, or can't.
pub fn empty_state(icon: &'static str, title: impl Into<SharedString>, body: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .py_16()
        .child(icon_tile(icon, theme::muted(), 44.))
        .child(
            div().mt_1().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(theme::fg()).child(title.into()),
        )
        .child(div().max_w(px(440.)).text_center().text_size(px(12.)).text_color(theme::muted()).child(body.into()))
}

/// A vertical scrollbar laid over a scroll area (its parent must be `relative`): shown while the
/// pointer is over the area and while it scrolls, draggable.
pub fn vertical_scrollbar<H>(id: impl Into<ElementId>, handle: &H) -> Div
where
    H: gpui_kit::component::scroll::ScrollbarHandle + Clone,
{
    use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
    div()
        .absolute()
        .inset_0()
        .child(Scrollbar::vertical(handle).id(id).mode(ScrollbarMode::Hover).viewport_from_layout())
}
