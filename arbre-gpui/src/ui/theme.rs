//! Design tokens and shared widgets: every view takes its colours from here.
//!
//! Dark plum surfaces, serif headings, and yellow reserved for the selected
//! person and for what needs attention.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use gpui::{
    App, Div, ElementId, Image, ImageFormat, Img, Rgba, SharedString, Stateful, Window, div, img,
    prelude::*, px, rgb,
};
use gpui_base::{SelectableText, TextSelection};
use gpui_component::theme::{Theme, ThemeMode};

use crate::view_model::ProofLevel;

/// Window background, behind the cards.
pub const BG: u32 = 0x2a1a24;
/// Sidebar, top bar and side panel.
pub const BAR: u32 = 0x1c1119;
/// Cards and controls.
pub const SURFACE: u32 = 0x372532;
/// Hovered cards and controls.
pub const SURFACE_HOVER: u32 = 0x463042;
/// Recessed areas: tracks, quotes, inputs.
pub const SUNKEN: u32 = 0x221520;
pub const BORDER: u32 = 0x4d3747;

pub const TEXT: u32 = 0xf6eef3;
pub const TEXT_SOFT: u32 = 0xd6c5d0;
pub const MUTED: u32 = 0xa9929f;
pub const FAINT: u32 = 0x826d7a;

/// Links, active navigation and primary actions.
pub const ACCENT: u32 = 0xe48fb4;
pub const ACCENT_SOFT: u32 = 0x4e2b41;
/// Selected text, readable on every background above.
pub const SELECTION: u32 = 0x2f5d8a;
/// Chosen person and attention only.
pub const HIGHLIGHT: u32 = 0xfacc15;
pub const HIGHLIGHT_SOFT: u32 = 0x4a3a17;

pub const DANGER: u32 = 0xf87171;
pub const DANGER_SOFT: u32 = 0x45202a;
pub const WARNING: u32 = 0xfbbf24;
pub const WARNING_SOFT: u32 = 0x43301c;
pub const SUCCESS: u32 = 0x4ade80;

pub const PROOF_A: u32 = 0x4ade80;
pub const PROOF_B: u32 = 0xf2b84b;
pub const PROOF_C: u32 = 0x7cb0ff;
pub const PROOF_OTHER: u32 = 0xc4a1ff;
pub const PROOF_NONE: u32 = 0x8b7784;

pub const SERIF: &str = "Georgia";

pub fn proof_color(level: ProofLevel) -> Rgba {
    rgb(match level {
        ProofLevel::A => PROOF_A,
        ProofLevel::B => PROOF_B,
        ProofLevel::C => PROOF_C,
        ProofLevel::Unrecognized => PROOF_OTHER,
        ProofLevel::None => PROOF_NONE,
    })
}

/// Aligns the widgets of the component library with the application.
pub fn init(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        theme.background = rgb(SUNKEN).into();
        theme.foreground = rgb(TEXT).into();
        theme.border = rgb(BORDER).into();
        theme.input = rgb(BORDER).into();
        theme.ring = rgb(ACCENT).into();
        theme.caret = rgb(ACCENT).into();
        theme.primary = rgb(ACCENT).into();
        theme.primary_foreground = rgb(BAR).into();
        theme.muted = rgb(SURFACE).into();
        theme.muted_foreground = rgb(MUTED).into();
        theme.popover = rgb(SURFACE).into();
        theme.popover_foreground = rgb(TEXT).into();
        theme.selection = rgb(SELECTION).into();
        theme.scrollbar = rgb(BG).opacity(0.).into();
    });
}

pub fn element_id(text: impl Into<SharedString>) -> ElementId {
    ElementId::Name(text.into())
}

thread_local! {
    /// How many times each text was shown in the frame being drawn.
    static SHOWN: RefCell<HashMap<SharedString, usize>> = RefCell::default();
}

/// Forgets the texts of the last frame. Called first when drawing the window.
pub fn start_frame() {
    SHOWN.with_borrow_mut(HashMap::clear);
}

/// Text that can be selected with the mouse, then copied with Ctrl+C. Its
/// identity is the text itself and its rank among equal ones, so that a
/// selection survives a redraw.
pub fn text(content: impl Into<SharedString>) -> SelectableText {
    let content = content.into();
    let rank = SHOWN.with_borrow_mut(|shown| {
        let rank = shown.entry(content.clone()).or_default();
        *rank += 1;
        *rank
    });
    SelectableText::new(element_id(format!("text-{rank}-{content}")), content).in_paint_order()
}

/// Whether the click that just ended was selecting text: a card should then
/// stay as it is instead of opening.
pub fn selecting(window: &mut Window, cx: &mut App) -> bool {
    TextSelection::has_selection(window, cx)
}

/// A clickable control; `active` marks the current choice.
pub fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(element_id(id))
        .flex_none()
        .px_3()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(if active { ACCENT } else { BORDER }))
        .bg(rgb(if active { ACCENT_SOFT } else { SURFACE }))
        .text_sm()
        .text_color(rgb(if active { TEXT } else { TEXT_SOFT }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(SURFACE_HOVER)))
        .child(label.into())
}

/// « 1 personne », « 12 personnes » : regular French plural of one word.
pub fn count(number: usize, noun: &str) -> String {
    let plural = if number > 1 { "s" } else { "" };
    format!("{number} {noun}{plural}")
}

/// Controls that belong together, drawn as one strip.
pub fn control_group() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .p_1()
        .rounded_lg()
        .bg(rgb(SUNKEN))
}

pub fn card() -> Div {
    div()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(SURFACE))
}

pub fn pill(label: impl Into<SharedString>, color: Rgba) -> Div {
    div()
        .flex_none()
        .px_2()
        .rounded_full()
        .border_1()
        .border_color(color.opacity(0.55))
        .bg(color.opacity(0.14))
        .text_xs()
        .text_color(color)
        .child(label.into())
}

pub fn title(text: impl Into<SharedString>) -> Div {
    div()
        .font_family(SERIF)
        .text_xl()
        .text_color(rgb(TEXT))
        .child(self::text(text))
}

pub fn section_title(text: impl Into<SharedString>) -> Div {
    div()
        .font_family(SERIF)
        .text_base()
        .text_color(rgb(TEXT))
        .child(self::text(text))
}

/// Small capitals label above a group.
pub fn overline(text: impl Into<SharedString>) -> Div {
    div().text_xs().text_color(rgb(MUTED)).child(text.into())
}

/// The application logo: rainbow tree of V shapes. Rendered from an
/// embedded PNG (`assets/logo-ui.png`, regenerated by
/// `scripts/generer_logo_arbre.py`): GPUI's `svg()` element only paints a
/// monochrome alpha mask tinted by the text colour (and nothing at all
/// without one), which cannot show the logo's colours.
pub fn logo(taille: f32) -> Img {
    img(Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../assets/logo-ui.png").to_vec(),
    )))
    .w(px(taille))
    .h(px(taille))
    .flex_none()
}

/// Secondary explanation, kept quiet.
pub fn hint(text: impl Into<SharedString>) -> Div {
    div()
        .max_w(px(760.))
        .text_xs()
        .text_color(rgb(FAINT))
        .child(self::text(text))
}

/// Heading of a view: title, one line of context, controls on the right.
pub fn view_header(
    heading: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    controls: impl IntoIterator<Item = Div>,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .child(title(heading))
                .child(div().text_sm().text_color(rgb(MUTED)).child(text(subtitle))),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .children(controls),
        )
}

pub fn stat_tile(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Div {
    card()
        .flex_1()
        .min_w(px(150.))
        .child(
            div()
                .font_family(SERIF)
                .text_2xl()
                .text_color(rgb(TEXT))
                .child(value.into()),
        )
        .child(div().text_sm().text_color(rgb(MUTED)).child(label.into()))
}
