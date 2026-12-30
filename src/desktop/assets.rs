use gpui_kit::{AssetSource, SharedString, component::Icon};
use std::borrow::Cow;

pub struct Assets;

// The component bundle covers the standard controls. Only these extra
// application icons need to be linked from the full Lucide catalog.
gpui_kit::assets::icon_assets!(ExtraIcons, [FileDown, FilePlus, Save, X]);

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
            "arrow-left",
            "arrow-right",
            "bg-color",
            "bold",
            "check",
            "chevron-left",
            "chevron-right",
            "chevron",
            "chevrons-left",
            "chevrons-right",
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
            "panel-right",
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
            "window-restore",
            "wrap-text"
        );
        if let Some(svg) = ExtraIcons.load(path)? {
            return Ok(Some(svg));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        Ok(paths)
    }
}

pub fn icon(name: &str) -> Icon {
    Icon::default().path(format!("marktype/editor/{name}.svg"))
}

#[test]
fn application_icons_resolve_in_the_reduced_bundle() {
    use gpui_kit::assets::IconName::*;
    for icon in [
        ArrowDown,
        ArrowUp,
        Check,
        ChevronsUpDown,
        ChevronUp,
        CircleCheck,
        CircleX,
        ExternalLink,
        FileDown,
        FilePlus,
        FileText,
        Folder,
        FolderOpen,
        Info,
        Moon,
        Palette,
        Save,
        Search,
        Settings,
        Sun,
        TriangleAlert,
        X,
    ] {
        let path = icon.path();
        assert!(Assets.load(&path).unwrap().is_some(), "{path}");
    }
    assert!(Assets.load("marktype/editor/bold.svg").unwrap().is_some());
    assert!(
        Assets
            .load("marktype/editor/wrap-text.svg")
            .unwrap()
            .is_some()
    );
}
