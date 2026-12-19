//! Desktop application entry point, keybindings, Windows single-instance IPC, and JumpList sync.

pub mod assets;
pub mod controls;
pub mod editor_i18n;
pub mod export_dialog;
pub(crate) mod files;
pub mod find_bar;
pub mod highlight;
pub mod html_preview;
pub mod math_preview;
pub mod media;
pub mod mermaid_preview;
pub mod navigation;
pub mod platform;
pub mod prose_view;
pub mod recovery;
pub mod release_notes;
mod s3;
pub mod settings_view;
pub mod theme;
pub mod ui;
pub mod updater;
pub mod workbench;
pub mod writer;

use gpui_kit::component::TitleBar;
use gpui_kit::{
    App, AppContext, Bounds, KeyBinding, Keystroke, QuitMode, Size, WindowBounds, WindowOptions,
    actions, application, open_window, px, size,
};
use marktype_win::single_instance::{Election, LaunchPayload, elect_or_forward};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use workbench::Workbench;

actions!(
    marktype,
    [
        NewDocument,
        Toolbox,
        WorkspaceSearch,
        NavBack,
        NavForward,
        ReopenTab,
        NewFromTemplate,
        ShowHistory,
        ShowImages,
        InsertSnippet,
        OpenDocument,
        OpenFolder,
        SwitchWorkspace,
        SaveDocument,
        SaveAsDocument,
        SaveAllDocuments,
        CloseDocument,
        NextDocument,
        PreviousDocument,
        ActivateTab1,
        ActivateTab2,
        ActivateTab3,
        ActivateTab4,
        ActivateTab5,
        ActivateTab6,
        ActivateTab7,
        ActivateTab8,
        ActivateLastTab,
        ToggleSidebar,
        ToggleToc,
        ToggleReadingMode,
        Search,
        OpenReplace,
        FindNext,
        FindPrev,
        ToggleSource,
        ToggleParagraphFocus,
        ToggleTypewriter,
        ToggleZenMode,
        CommandPalette,
        ShortcutsHelp,
        OpenSettings,
        ExportHtml,
        ExportTypst,
        Dismiss,
        Quit
    ]
);

pub const APP_ID: &str = "dev.marktype.app";

fn user_pipe_name() -> String {
    let raw = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "user".into());
    let sanitized: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(32)
        .collect();
    let suffix = if sanitized.is_empty() {
        "user"
    } else {
        sanitized.as_str()
    };
    format!(r"\\.\pipe\marktype-single-instance-v1-{suffix}")
}

#[derive(Default)]
struct LaunchArgs {
    preview: bool,
    new_window: bool,
    paths: Vec<PathBuf>,
}

fn parse_launch_args(args: impl IntoIterator<Item = std::ffi::OsString>) -> LaunchArgs {
    let mut launch = LaunchArgs::default();
    let mut options = true;
    for arg in args {
        if options && arg.to_string_lossy().starts_with('-') {
            match arg.to_str() {
                Some("--preview") => launch.preview = true,
                Some("--new-window") => launch.new_window = true,
                Some("--") => options = false,
                _ => {}
            }
        } else {
            // Resolve in the caller's working directory, before IPC or session
            // persistence. Canonicalization would bypass symlink checks on open.
            match std::path::absolute(&arg) {
                Ok(path) => launch.paths.push(path),
                Err(error) => eprintln!("Could not resolve {arg:?}: {error}"),
            }
        }
    }
    launch
}

pub fn run() {
    let LaunchArgs {
        preview,
        new_window,
        paths: initial_paths,
    } = parse_launch_args(std::env::args_os().skip(1));
    let preview = preview || std::env::var("MARKTYPE_EPHEMERAL").is_ok_and(|s| s == "1");
    let (ipc_tx, ipc_rx) = std::sync::mpsc::channel::<LaunchPayload>();
    let _instance_guard = if preview || new_window {
        None
    } else {
        let pipe_name = user_pipe_name();
        match elect_or_forward(&pipe_name, false, &initial_paths, move |payload| {
            let _ = ipc_tx.send(payload);
        }) {
            Election::Forwarded => return,
            Election::Primary(guard) => Some(guard),
            Election::Standalone => None,
        }
    };

    if !preview {
        marktype_win::jumplist::set_app_user_model_id(APP_ID);
    }

    let app = application().with_assets(assets::Assets);
    app.run(move |cx| {
        gpui_kit::init(cx);
        theme::THEME_FAMILIES[0].light.apply(cx);
        writer::bind(cx);
        bind_default_app_keys(cx);
        cx.set_app_identity(
            if preview {
                "dev.marktype.preview"
            } else {
                APP_ID
            },
            "MarkType",
        );
        cx.set_quit_mode(QuitMode::LastWindowClosed);

        let prefs = if preview {
            crate::preferences::Preferences::default()
        } else {
            crate::preferences::load_preferences(&crate::session::default_app_data_dir())
        };
        let opts = window_options(&prefs, cx);
        let init_paths_clone = initial_paths.clone();

        let open_task = open_window(opts, cx, move |window, cx| {
            let wb = cx.new(|cx| Workbench::new(preview, init_paths_clone, window, cx));
            let wb_close = wb.clone();
            window.on_window_should_close(cx, move |window, cx| {
                wb_close.update(cx, |wb, cx| wb.handle_window_should_close(window, cx))
            });
            wb
        });
        cx.spawn(async move |cx| {
            let Ok((win_handle, wb_entity)) = open_task.await else {
                return;
            };
            if preview {
                return;
            }
            #[cfg(target_os = "windows")]
            updater::confirm_update_startup();
            let mut pending_paths = Vec::new();
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                let mut activate = false;
                while let Ok(payload) = ipc_rx.try_recv() {
                    activate = true;
                    // Older senders may send paths relative to an unknown directory.
                    pending_paths.extend(payload.paths.into_iter().filter(|p| p.is_absolute()));
                }
                if activate || !pending_paths.is_empty() {
                    cx.update(|cx| {
                        let _ = win_handle.update(cx, |_, window, cx| {
                            if activate {
                                window.activate_window();
                            }
                            wb_entity.update(cx, |wb, cx| {
                                if !pending_paths.is_empty() && wb.can_open_external_paths() {
                                    wb.open_external_paths(
                                        std::mem::take(&mut pending_paths),
                                        window,
                                        cx,
                                    );
                                }
                            });
                        });
                    });
                }
            }
        })
        .detach();
    });
}

fn window_options(prefs: &crate::preferences::Preferences, cx: &App) -> WindowOptions {
    let w = prefs.window_width.clamp(800.0, 2400.0);
    let h = prefs.window_height.clamp(560.0, 1600.0);
    let restored = if let (Some(x), Some(y)) = (prefs.window_x, prefs.window_y)
        && cx.displays().iter().any(|d| {
            let b = d.bounds();
            x + w > f32::from(b.left()) + 64.0
                && x < f32::from(b.right()) - 64.0
                && y + 64.0 > f32::from(b.top())
                && y < f32::from(b.bottom()) - 64.0
        }) {
        Bounds::new(gpui_kit::point(px(x), px(y)), size(px(w), px(h)))
    } else {
        Bounds::centered(None, size(px(w), px(h)), cx)
    };
    let mut opts = TitleBar::window_options();
    opts.window_bounds = Some(if prefs.window_maximized {
        WindowBounds::Maximized(restored)
    } else {
        WindowBounds::Windowed(restored)
    });
    opts.window_min_size = Some(Size {
        width: px(760.0),
        height: px(520.0),
    });
    opts
}

fn bind_default_app_keys(cx: &mut App) {
    cx.bind_keys(default_app_bindings());
}

fn default_app_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("ctrl-n", NewDocument, Some("MarkType")),
        KeyBinding::new("ctrl-alt-t", Toolbox, Some("MarkType")),
        KeyBinding::new("ctrl-shift-f", WorkspaceSearch, Some("MarkType")),
        KeyBinding::new("ctrl-alt-left", NavBack, Some("MarkType")),
        KeyBinding::new("ctrl-alt-right", NavForward, Some("MarkType")),
        KeyBinding::new("ctrl-shift-t", ReopenTab, Some("MarkType")),
        KeyBinding::new("ctrl-shift-n", NewFromTemplate, Some("MarkType")),
        KeyBinding::new("ctrl-alt-h", ShowHistory, Some("MarkType")),
        KeyBinding::new("ctrl-alt-i", ShowImages, Some("MarkType")),
        KeyBinding::new("ctrl-alt-j", InsertSnippet, Some("MarkType")),
        KeyBinding::new("ctrl-o", OpenDocument, Some("MarkType")),
        KeyBinding::new("ctrl-shift-o", OpenFolder, Some("MarkType")),
        KeyBinding::new("ctrl-alt-o", SwitchWorkspace, Some("MarkType")),
        KeyBinding::new("ctrl-s", SaveDocument, Some("MarkType")),
        KeyBinding::new("ctrl-shift-s", SaveAsDocument, Some("MarkType")),
        KeyBinding::new("ctrl-alt-s", SaveAllDocuments, Some("MarkType")),
        KeyBinding::new("ctrl-w", CloseDocument, Some("MarkType")),
        KeyBinding::new("ctrl-tab", NextDocument, Some("MarkType")),
        KeyBinding::new("ctrl-shift-tab", PreviousDocument, Some("MarkType")),
        KeyBinding::new("alt-1", ActivateTab1, Some("MarkType")),
        KeyBinding::new("alt-2", ActivateTab2, Some("MarkType")),
        KeyBinding::new("alt-3", ActivateTab3, Some("MarkType")),
        KeyBinding::new("alt-4", ActivateTab4, Some("MarkType")),
        KeyBinding::new("alt-5", ActivateTab5, Some("MarkType")),
        KeyBinding::new("alt-6", ActivateTab6, Some("MarkType")),
        KeyBinding::new("alt-7", ActivateTab7, Some("MarkType")),
        KeyBinding::new("alt-8", ActivateTab8, Some("MarkType")),
        KeyBinding::new("alt-9", ActivateLastTab, Some("MarkType")),
        KeyBinding::new("ctrl-\\", ToggleSidebar, Some("MarkType")),
        KeyBinding::new("ctrl-shift-l", ToggleToc, Some("MarkType")),
        KeyBinding::new("ctrl-shift-r", ToggleReadingMode, Some("MarkType")),
        KeyBinding::new("ctrl-f", Search, Some("MarkType")),
        KeyBinding::new("ctrl-h", OpenReplace, Some("MarkType")),
        KeyBinding::new("f3", FindNext, Some("MarkType")),
        KeyBinding::new("shift-f3", FindPrev, Some("MarkType")),
        KeyBinding::new("ctrl-shift-m", ToggleSource, Some("MarkType")),
        KeyBinding::new("f8", ToggleParagraphFocus, Some("MarkType")),
        KeyBinding::new("f9", ToggleTypewriter, Some("MarkType")),
        KeyBinding::new("f11", ToggleZenMode, Some("MarkType")),
        KeyBinding::new("ctrl-p", CommandPalette, Some("MarkType")),
        KeyBinding::new("ctrl-/", ShortcutsHelp, Some("MarkType")),
        KeyBinding::new("ctrl-,", OpenSettings, Some("MarkType")),
        KeyBinding::new("ctrl-shift-e", ExportHtml, Some("MarkType")),
        KeyBinding::new("ctrl-shift-p", ExportTypst, Some("MarkType")),
        KeyBinding::new("escape", Dismiss, Some("MarkType")),
        KeyBinding::new("escape", Dismiss, Some("MarkTypeModal")),
        KeyBinding::new("ctrl-q", Quit, Some("MarkType")),
    ]
}

/// Build from the actual platform bindings, including non-configurable app
/// commands. Keep only stable strings here (GPUI bindings are thread-local).
pub(crate) fn reserved_shortcut(binding: &str) -> Option<&'static str> {
    static RESERVED: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let keys = RESERVED.get_or_init(|| {
        let mut reserved = BTreeMap::new();
        for (bindings, app) in [
            (default_app_bindings(), true),
            (writer::editor_key_bindings(), false),
        ] {
            for key in bindings {
                let [stroke] = key.keystrokes() else { continue };
                let Some(chord) = keystroke_to_binding(stroke.inner()) else {
                    continue;
                };
                if app
                    && crate::preferences::CUSTOMIZABLE_SHORTCUTS
                        .iter()
                        .any(|s| s.default_win == chord)
                {
                    continue;
                }
                let action = key.action().name().rsplit("::").next().unwrap_or_default();
                reserved.insert(chord, action.to_owned());
            }
        }
        reserved
    });
    let parsed = Keystroke::parse(intern_shortcut(binding.trim())?).ok()?;
    keys.get(&keystroke_to_binding(&parsed)?)
        .map(String::as_str)
}

fn intern_shortcut(raw: &str) -> Option<&'static str> {
    use std::collections::HashSet;
    static INTERNED: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let pool = INTERNED.get_or_init(|| Mutex::new(HashSet::new()));
    let mut set = pool.lock().ok()?;
    if let Some(&existing) = set.get(raw) {
        return Some(existing);
    }
    if set.len() >= 256 {
        return None;
    }
    let leaked: &'static str = Box::leak(raw.to_owned().into_boxed_str());
    set.insert(leaked);
    Some(leaked)
}

pub(crate) fn valid_gpui_shortcut(raw: &str) -> bool {
    let trimmed = raw.trim();
    if !crate::preferences::valid_shortcut_binding(trimmed) {
        return false;
    }
    intern_shortcut(trimmed).is_some_and(|s| Keystroke::parse(s).is_ok())
}

pub(crate) fn apply_custom_shortcuts(overrides: &BTreeMap<String, String>, cx: &mut App) {
    static PREV_BOUND: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();

    let prev_lock = PREV_BOUND.get_or_init(|| Mutex::new(Vec::new()));
    let mut unbinds = Vec::new();
    for spec in crate::preferences::CUSTOMIZABLE_SHORTCUTS {
        unbinds.push(KeyBinding::new(
            spec.default_win,
            gpui_kit::NoAction,
            Some("MarkType"),
        ));
    }
    if let Ok(prev) = prev_lock.lock() {
        for &k in prev.iter() {
            if !k.is_empty() {
                unbinds.push(KeyBinding::new(k, gpui_kit::NoAction, Some("MarkType")));
            }
        }
    }
    cx.bind_keys(unbinds);

    let mut bindings = Vec::new();
    let mut bound_keys = Vec::new();
    for spec in crate::preferences::CUSTOMIZABLE_SHORTCUTS {
        let eff = overrides
            .get(spec.id)
            .filter(|raw| valid_gpui_shortcut(raw) && reserved_shortcut(raw).is_none())
            .and_then(|raw| intern_shortcut(raw.trim()))
            .unwrap_or(spec.default_win);
        if eff.is_empty() {
            continue;
        }
        bound_keys.push(eff);
        match spec.id {
            "new_doc" => bindings.push(KeyBinding::new(eff, NewDocument, Some("MarkType"))),
            "open_doc" => bindings.push(KeyBinding::new(eff, OpenDocument, Some("MarkType"))),
            "open_folder" => bindings.push(KeyBinding::new(eff, OpenFolder, Some("MarkType"))),
            "switch_workspace" => {
                bindings.push(KeyBinding::new(eff, SwitchWorkspace, Some("MarkType")))
            }
            "save_doc" => bindings.push(KeyBinding::new(eff, SaveDocument, Some("MarkType"))),
            "save_as" => bindings.push(KeyBinding::new(eff, SaveAsDocument, Some("MarkType"))),
            "close_doc" => bindings.push(KeyBinding::new(eff, CloseDocument, Some("MarkType"))),
            "command_palette" => {
                bindings.push(KeyBinding::new(eff, CommandPalette, Some("MarkType")))
            }
            "toggle_sidebar" => {
                bindings.push(KeyBinding::new(eff, ToggleSidebar, Some("MarkType")))
            }
            "find_replace" => bindings.push(KeyBinding::new(eff, Search, Some("MarkType"))),
            "open_replace" => bindings.push(KeyBinding::new(eff, OpenReplace, Some("MarkType"))),
            "toggle_source" => bindings.push(KeyBinding::new(eff, ToggleSource, Some("MarkType"))),
            "export_html" => bindings.push(KeyBinding::new(eff, ExportHtml, Some("MarkType"))),
            "export_typst" => bindings.push(KeyBinding::new(eff, ExportTypst, Some("MarkType"))),
            "settings" => bindings.push(KeyBinding::new(eff, OpenSettings, Some("MarkType"))),
            "shortcuts_help" => {
                bindings.push(KeyBinding::new(eff, ShortcutsHelp, Some("MarkType")))
            }
            "paragraph_focus" => {
                bindings.push(KeyBinding::new(eff, ToggleParagraphFocus, Some("MarkType")))
            }
            "typewriter" => bindings.push(KeyBinding::new(eff, ToggleTypewriter, Some("MarkType"))),
            "quit" => bindings.push(KeyBinding::new(eff, Quit, Some("MarkType"))),
            _ => {}
        }
    }
    cx.bind_keys(bindings);
    if let Ok(mut prev) = prev_lock.lock() {
        *prev = bound_keys;
    }
}

pub(crate) fn keystroke_to_binding(ks: &Keystroke) -> Option<String> {
    let key = ks.key.to_ascii_lowercase();
    if key.is_empty()
        || matches!(
            key.as_str(),
            "control" | "shift" | "alt" | "platform" | "meta" | "super" | "fn" | "capslock"
        )
    {
        return None;
    }
    let is_fn =
        key.starts_with('f') && key.len() >= 2 && key[1..].bytes().all(|b| b.is_ascii_digit());
    let has_mod = ks.modifiers.control || ks.modifiers.platform || ks.modifiers.alt;
    if !has_mod && !is_fn {
        return None;
    }
    let mut parts = Vec::new();
    if ks.modifiers.control {
        parts.push("ctrl");
    }
    if ks.modifiers.platform {
        parts.push("cmd");
    }
    if ks.modifiers.alt {
        parts.push("alt");
    }
    if ks.modifiers.shift {
        parts.push("shift");
    }
    parts.push(&key);
    let out = parts.join("-");
    crate::preferences::valid_shortcut_binding(&out).then_some(out)
}

pub(crate) fn sync_windows_jumplist(recent: &[PathBuf], cx: &App) {
    let _ = cx;
    if let Ok(exe) = std::env::current_exe() {
        let list = recent.to_vec();
        let _ = std::thread::Builder::new()
            .name("marktype-jumplist".into())
            .spawn(move || {
                let _ = marktype_win::jumplist::sync_recent_jumplist(APP_ID, &exe, &list);
            });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    #[test]
    fn launch_resolves_files_and_folders_before_forwarding_or_restore() {
        let cwd = std::env::current_dir().unwrap();
        let full_path = cwd.join("existing.md");
        let launch = super::parse_launch_args([
            "--new-window".into(),
            "notes".into(),
            "报告 1.md".into(),
            full_path.clone().into_os_string(),
            "--".into(),
            "-draft.md".into(),
        ]);
        assert!(launch.new_window);
        assert_eq!(
            launch.paths,
            [
                cwd.join("notes"),
                cwd.join("报告 1.md"),
                full_path,
                cwd.join("-draft.md")
            ]
        );
    }

    #[test]
    fn app_and_canvas_shortcuts_have_zero_duplicates_or_shadows() {
        let mut keys = HashSet::new();
        for spec in crate::preferences::CUSTOMIZABLE_SHORTCUTS {
            assert!(keys.insert(spec.default_win));
            #[cfg(not(target_os = "macos"))]
            assert_eq!(
                super::reserved_shortcut(spec.default_win),
                None,
                "{}",
                spec.id
            );
        }
        for key in [
            "ctrl-tab",
            "ctrl-alt-s",
            "ctrl-shift-l",
            "ctrl-alt-t",
            "ctrl-shift-f",
            "ctrl-alt-left",
            "ctrl-alt-right",
            "ctrl-shift-t",
            "ctrl-shift-n",
            "ctrl-alt-h",
            "ctrl-alt-i",
            "ctrl-alt-j",
            "alt-9",
            "alt-shift-up",
        ] {
            assert!(super::reserved_shortcut(key).is_some(), "{key}");
        }
        #[cfg(not(target_os = "macos"))]
        for key in [
            "ctrl-shift-backspace",
            "ctrl-u",
            "ctrl-1",
            "ctrl-k",
            "ctrl-enter",
            "ctrl-shift-v",
        ] {
            assert!(super::reserved_shortcut(key).is_some(), "{key}");
        }
    }

    #[test]
    fn valid_gpui_shortcut_rejects_unparseable_keys_and_accepts_defaults() {
        for spec in crate::preferences::CUSTOMIZABLE_SHORTCUTS {
            assert!(
                super::valid_gpui_shortcut(spec.default_win),
                "Default shortcut {} ({}) must parse cleanly in GPUI",
                spec.id,
                spec.default_win
            );
        }
        assert!(super::valid_gpui_shortcut("ctrl--"));
        assert!(!super::valid_gpui_shortcut("ctrl-badmod-s"));
        assert!(!super::valid_gpui_shortcut("bogus"));
        assert!(!super::valid_gpui_shortcut("ctrl-"));
        assert!(!super::valid_gpui_shortcut("ctrl-ctrl-s"));
        assert!(!super::valid_gpui_shortcut("f0"));
        assert!(!super::valid_gpui_shortcut("f25"));
    }
}
