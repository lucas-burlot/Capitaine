//! The app's buttons, the same everywhere: in bars (icon buttons), on cards (buttons), in panels
//! (pills and small icon buttons), and keyboard hints.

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
