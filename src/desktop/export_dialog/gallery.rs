//! The gallery previews fixed example text. Browsing does not touch the user's
//! work, run third-party templates, or change export options before Apply.
use super::*;
use gpui_kit::{Image, ImageFormat, ScrollHandle};
use std::sync::Arc;

mod view;
pub(super) use view::template_picker;

#[derive(Clone, Copy)]
pub(crate) enum GalleryAction {
    Open,
    Back,
    Select(usize),
    Zoom(bool),
    Apply,
    New,
    Accent(usize),
    Cover(bool),
    Toc(bool),
    Save,
    Import,
    PickFile,
    Install,
    Reveal,
    Folder,
    Refresh,
    Issues,
    Sample,
}

pub(crate) type GalleryCb = Rc<dyn Fn(GalleryAction, &mut Window, &mut App)>;

pub(crate) struct Draft {
    pub name: Entity<InputState>,
    pub accent: usize,
    pub cover: bool,
    pub toc: bool,
}

pub(crate) enum Pane {
    Browse,
    Zoom { cover: bool },
    Create(Draft),
    Import(Entity<InputState>),
    Issues,
}

pub(crate) struct Gallery {
    pub index: usize,
    pub pane: Pane,
    pub read_only: bool,
    pub from_settings: bool,
    pub notice: Option<(FeedbackTone, String)>,
    pub scroll: ScrollHandle,
    pub pending: Option<Arc<()>>,
    sheets: Vec<Option<[Arc<Image>; 2]>>,
    // Retain at most one explicitly rendered custom preview until Refresh or Close.
    last_sample: Option<(usize, Arc<Image>)>,
}

// Pre-rendered on the same path as the export engine. Keep one cache per
// open gallery and release the decoded GPU images when the gallery closes.
fn samples(id: &str, english: bool) -> Option<[&'static [u8]; 2]> {
    macro_rules! pair {
        ($name:literal, $lang:literal) => {
            [
                include_bytes!(concat!(
                    "../../../assets/template-samples/",
                    $name,
                    "/",
                    $lang,
                    "-cover.png"
                ))
                .as_slice(),
                include_bytes!(concat!(
                    "../../../assets/template-samples/",
                    $name,
                    "/",
                    $lang,
                    "-body.png"
                ))
                .as_slice(),
            ]
        };
    }
    macro_rules! library {
        ($($name:literal),+) => {
            match id {
                $($name => Some(if english { pair!($name, "en") } else { pair!($name, "zh") }),)+
                _ => None,
            }
        };
    }
    library!(
        "tech-doc",
        "formal-spec",
        "brief-report",
        "ink-essay",
        "research-paper",
        "field-notes"
    )
}

impl Gallery {
    pub fn new(
        templates: &[TemplateConfig],
        id: &str,
        english: bool,
        read_only: bool,
        from_settings: bool,
    ) -> Self {
        let index = templates.iter().position(|t| t.id == id).unwrap_or(0);
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(index);
        let sheets = templates
            .iter()
            .map(|t| {
                samples(&t.id, english).map(|pages| {
                    pages.map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec())))
                })
            })
            .collect();
        Self {
            index,
            pane: Pane::Browse,
            read_only,
            from_settings,
            notice: None,
            scroll,
            pending: None,
            sheets,
            last_sample: None,
        }
    }

    pub fn remember_sample(&mut self, page: Arc<Image>, cx: &mut App) {
        if let Some((_, old)) = self.last_sample.replace((self.index, page)) {
            old.remove_asset(cx);
        }
    }

    pub fn release(self, cx: &mut App) {
        if let Some((_, page)) = self.last_sample {
            page.remove_asset(cx);
        }
        for page in self.sheets.into_iter().flatten().flatten() {
            page.remove_asset(cx);
        }
    }

    pub fn key(&self, key: &str, count: usize) -> Option<GalleryAction> {
        use GalleryAction::*;
        match (&self.pane, key) {
            (_, "escape") => Some(Back),
            (Pane::Create(_), "enter") => Some(Save),
            (Pane::Import(_), "enter") => Some(Install),
            (Pane::Browse | Pane::Zoom { .. }, "enter") => Some(Apply),
            (Pane::Browse, "left" | "right")
                if self.sheets.get(self.index).is_some_and(Option::is_some) =>
            {
                Some(Zoom(key == "left"))
            }
            (Pane::Browse, "up") => Some(Select(self.index.saturating_sub(1))),
            (Pane::Browse, "down") if self.index + 1 < count => Some(Select(self.index + 1)),
            (Pane::Zoom { .. }, "left") => Some(Zoom(true)),
            (Pane::Zoom { .. }, "right") => Some(Zoom(false)),
            _ => None,
        }
    }
}

// Each accent has a companion dark ink and a light tint so headings, lines
// and artwork remain legible in print. The first option preserves the source.
pub(crate) const ACCENTS: &[(&str, u32)] = &[
    ("original", 0),
    ("ocean", 0x235C91),
    ("pine", 0x1A7160),
    ("copper", 0xAE4D25),
    ("berry", 0x983758),
    ("iris", 0x644A9B),
    ("graphite", 0x414A57),
];

pub(crate) fn customize(template: &TemplateConfig, draft: &Draft) -> TemplateConfig {
    let mut copy = template.clone();
    copy.defaults.show_cover = draft.cover;
    copy.defaults.show_toc = draft.toc;
    if let Some(&(_, color)) = ACCENTS.get(draft.accent).filter(|_| draft.accent != 0) {
        copy.entry_source = recolor(&copy.entry_source, color);
    }
    copy
}

fn recolor(source: &str, color: u32) -> String {
    use crate::desktop::theme::mix_rgb;
    // Only replace simple, named palette definitions in the built-ins.
    // Literal colours inside user text, syntax themes and callouts are left alone.
    let mut result = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        if let Some((key, rest)) = line
            .strip_prefix("#let C-")
            .and_then(|s| s.split_once(" = mt-color(\"#"))
            && let Some(hex) = rest.trim_end().strip_suffix("\")")
            && hex.len() == 6
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            let value = match key {
                "ACCENT" | "LINK" | "INLINE" => Some(color),
                "TITLE" | "TABLE-INK" | "TABLE-RULE" | "OUTLINE" => Some(mix_rgb(color, 0, 0.34)),
                "WASH" | "FAINT" => Some(mix_rgb(color, 0xffffff, 0.79)),
                "TINT" => Some(mix_rgb(color, 0xffffff, 0.91)),
                "CARD" | "PALE" => Some(mix_rgb(color, 0xffffff, 0.95)),
                "JADE" => Some(mix_rgb(color, 0xffffff, 0.25)),
                "MINT" => Some(mix_rgb(color, 0xffffff, 0.62)),
                _ => None,
            };
            if let Some(value) = value {
                result.push_str(&line.replacen(hex, &format!("{value:06X}"), 1));
                continue;
            }
        }
        result.push_str(line);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::typst::templates::list_templates;

    #[test]
    fn all_builtins_have_distinct_offline_pages_in_both_languages() {
        for template in list_templates(None) {
            for english in [false, true] {
                let pages = samples(&template.id, english).unwrap();
                assert!(pages[0] != pages[1]);
                for bytes in pages {
                    let (w, h) = image::ImageReader::with_format(
                        std::io::Cursor::new(bytes),
                        image::ImageFormat::Png,
                    )
                    .into_dimensions()
                    .unwrap();
                    assert!(w >= 500 && h > w);
                }
            }
        }
    }

    #[test]
    fn changing_an_accent_keeps_the_body_and_label_placeholders() {
        for template in list_templates(None) {
            let result = recolor(&template.entry_source, 0x235C91);
            assert!(
                result.contains("#let C-ACCENT = mt-color(\"#235C91\")"),
                "{}",
                template.id
            );
            assert_eq!(result.matches("{{BODY}}").count(), 1);
            assert_eq!(
                result.matches("{{").count(),
                template.entry_source.matches("{{").count()
            );
        }
    }
}
