use gpui_kit::{AssetSource, SharedString, component::Icon};
use std::borrow::Cow;

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        macro_rules! icons {
            ($($name:literal),*) => {
                match path {
                    $(
                        concat!("marktype/editor/", $name, ".svg") => {
                            return Ok(Some(Cow::Borrowed(include_bytes!(concat!(
                                "../../assets/icons/editor/",
                                $name,
                                ".svg"
                            )))))
                        }
                    ),*,
                    _ => {}
                }
            };
        }
        icons!(
            "align-center",
            "align-left",
            "align-right",
            "appearance",
            "bg-color",
            "bold",
            "check",
            "chevron-right",
            "chevron",
            "chevrons-left",
            "close",
            "code",
            "col-after",
            "col-before",
            "col-delete",
            "copy",
            "diagram",
            "dirty",
            "divider",
            "edit",
            "exit-focus",
            "export",
            "eye",
            "file",
            "focus",
            "folder",
            "format",
            "github",
            "grip",
            "h1",
            "h2",
            "h3",
            "highlight",
            "history",
            "image",
            "italic",
            "link",
            "list",
            "lock",
            "math",
            "menu",
            "minus",
            "moon",
            "more",
            "next",
            "no-color",
            "numbered-list",
            "outline",
            "paragraph",
            "pin",
            "plus",
            "previous",
            "quote",
            "read",
            "recovery",
            "refresh",
            "row-above",
            "row-below",
            "row-delete",
            "save",
            "search",
            "settings",
            "sidebar",
            "sparkles",
            "strikethrough",
            "sun",
            "table",
            "task-list",
            "text-color",
            "trash",
            "underline",
            "undo",
            "wand",
            "window-close",
            "window-maximize",
            "window-minimize",
            "window-restore"
        );
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        gpui_kit::assets::AllAssets.list(path)
    }
}

pub fn icon(name: &str) -> Icon {
    Icon::default().path(format!("marktype/editor/{name}.svg"))
}
