//! PDF layout controls. A template switch changes defaults, not explicit choices.
use super::{ExportDialogState, labeled_field};
use crate::desktop::theme::Palette;
use crate::desktop::ui::{ButtonScale, ButtonTone, UiButton, UiSegmented, UiSwitch};
use crate::i18n::{UiLanguage, tr};
use gpui_kit::component::input::InputState;
use gpui_kit::{App, Entity, IntoElement, ParentElement, Styled, div, px};
use std::rc::Rc;

pub(crate) type LayoutCb = Rc<dyn Fn(LayoutAction, &mut App)>;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum LayoutAction {
    Expand,
    Compact,
    Standard,
    Spacious,
    Screen,
    ColorPrint,
    Monochrome,
    Chapter(Option<bool>),
    Title(&'static str),
    Header(&'static str),
    Paper(&'static str),
    PageNumbers(Option<bool>),
    Figures(Option<bool>),
    Duplex(bool),
    Wrap(bool),
    LineNumbers(bool),
    Language(bool),
}

impl ExportDialogState {
    pub fn update_layout(&mut self, action: LayoutAction) {
        use LayoutAction::*;
        let m = &mut self.metadata;
        match action {
            Expand => self.expanded = !self.expanded,
            Compact | Standard | Spacious => {
                m.compact = Some(action == Compact);
                m.layout.spacious = action == Spacious;
            }
            Screen | ColorPrint | Monochrome => {
                self.light_print = action != Screen;
                m.print_friendly = Some(self.light_print);
                m.layout.monochrome = action == Monochrome;
            }
            Chapter(v) => m.chapter_break = v,
            Title(v) => m.title_mode = v.into(),
            Header(v) => m.layout.header = v.into(),
            Paper(v) => m.paper = v.into(),
            PageNumbers(v) => m.layout.page_numbers = v,
            Figures(v) => m.layout.number_figures = v,
            Duplex(v) => m.layout.duplex = v,
            Wrap(v) => m.layout.wrap_code = Some(v),
            LineNumbers(v) => m.layout.line_numbers = v,
            Language(v) => m.layout.code_language = Some(v),
        }
    }
}

pub(super) fn layout_controls(
    state: &ExportDialogState,
    lang: UiLanguage,
    pal: Palette,
    margin: &Entity<InputState>,
    document_id: &Entity<InputState>,
    update: LayoutCb,
) -> impl IntoElement {
    use LayoutAction::*;
    let m = &state.metadata;
    let l = &m.layout;
    let label = |key: &str| tr(lang, &format!("export.{key}"));
    let note = |key: &str| {
        div()
            .text_size(px(12.5))
            .text_color(Palette::hsla(pal.muted))
            .child(label(key))
    };
    let row = |key: &'static str, options: &[(&str, LayoutAction)], selected: LayoutAction| {
        let mut choices = UiSegmented::new(key, pal);
        for &(name, value) in options {
            let cb = update.clone();
            let text = if matches!(name, "A4" | "A5" | "Letter") {
                name.to_owned()
            } else {
                label(name)
            };
            choices = choices.item(text, selected == value, move |_, cx| cb(value, cx));
        }
        div()
            .flex()
            .flex_wrap()
            .gap(px(8.0))
            .items_center()
            .child(div().w(px(122.)).text_size(px(13.)).child(label(key)))
            .child(choices)
    };
    let toggle = |key: &'static str, checked: bool, make: fn(bool) -> LayoutAction| {
        let cb = update.clone();
        UiSwitch::new(key, checked)
            .label(label(key))
            .on_toggle(move |v, _, cx| cb(make(v), cx))
    };
    let density = if m.compact == Some(true) {
        Compact
    } else if l.spacious {
        Spacious
    } else {
        Standard
    };
    let colors = if l.monochrome {
        Monochrome
    } else if state.light_print {
        ColorPrint
    } else {
        Screen
    };
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .text_color(Palette::hsla(pal.ink))
        .child(row(
            "density",
            &[
                ("compact", Compact),
                ("normal", Standard),
                ("spacious", Spacious),
            ],
            density,
        ))
        .child(row(
            "output_style",
            &[
                ("screen", Screen),
                ("color_print", ColorPrint),
                ("mono_print", Monochrome),
            ],
            colors,
        ));
    if l.monochrome {
        body = body.child(note("mono_note"));
    }
    if state
        .selected_template()
        .is_some_and(|t| t.layout_family().is_none())
    {
        body = body.child(note("template_note"));
    }
    let expand = update.clone();
    body = body.child(
        div().flex().child(
            UiButton::new(
                "exp-layout",
                label(if state.expanded {
                    "collapse"
                } else {
                    "advanced"
                }),
                pal,
            )
            .tone(ButtonTone::Secondary)
            .scale(ButtonScale::Sm)
            .on_click(move |_, _, cx| expand(Expand, cx)),
        ),
    );
    if !state.expanded {
        return body;
    }

    let header = match l.header.as_str() {
        "title" => Header("title"),
        "chapter" => Header("chapter"),
        "date" => Header("date"),
        "none" => Header("none"),
        _ => Header("auto"),
    };
    let paper = match m.paper.as_str() {
        "a4" => Paper("a4"),
        "a5" => Paper("a5"),
        "us-letter" => Paper("us-letter"),
        _ => Paper(""),
    };
    let title = match m.title_mode.as_str() {
        "keep" => Title("keep"),
        "hide" => Title("hide"),
        _ => Title("auto"),
    };
    let three = |make: fn(Option<bool>) -> LayoutAction| {
        [
            ("auto", make(None)),
            ("on", make(Some(true))),
            ("off", make(Some(false))),
        ]
    };
    body.child(row(
        "paper",
        &[
            ("auto", Paper("")),
            ("A4", Paper("a4")),
            ("A5", Paper("a5")),
            ("Letter", Paper("us-letter")),
        ],
        paper,
    ))
    .child(
        div()
            .grid()
            .grid_cols(2)
            .gap(px(8.))
            .child(labeled_field(label("margin"), margin, pal))
            .child(labeled_field(label("document_id"), document_id, pal)),
    )
    .child(row(
        "chapter_break",
        &[
            ("auto", Chapter(None)),
            ("chapter_new", Chapter(Some(true))),
            ("chapter_flow", Chapter(Some(false))),
        ],
        Chapter(m.chapter_break),
    ))
    .child(row(
        "title_mode",
        &[
            ("auto", Title("auto")),
            ("keep_title", Title("keep")),
            ("hide_title", Title("hide")),
        ],
        title,
    ))
    .child(row(
        "header",
        &[
            ("auto", Header("auto")),
            ("header_title", Header("title")),
            ("header_chapter", Header("chapter")),
            ("header_date", Header("date")),
            ("off", Header("none")),
        ],
        header,
    ))
    .child(row(
        "page_numbers",
        &three(PageNumbers),
        PageNumbers(l.page_numbers),
    ))
    .child(row(
        "number_figures",
        &three(Figures),
        Figures(l.number_figures),
    ))
    .child(
        div()
            .flex()
            .flex_wrap()
            .gap(px(14.))
            .child(toggle("duplex", l.duplex, Duplex))
            .child(toggle("wrap_code", l.wrap_code.unwrap_or(true), Wrap))
            .child(toggle("line_numbers", l.line_numbers, LineNumbers))
            .child(toggle(
                "code_language",
                l.code_language.unwrap_or(true),
                Language,
            )),
    )
}
