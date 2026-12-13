//! Platform shortcut label conventions for the MarkType editor chrome.

/// Formats a primary-modifier shortcut for the given OS (`⌘S` vs `Ctrl+S`).
pub fn format_shortcut(is_macos: bool, key: &str) -> String {
    if is_macos {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// Formats a Shift + primary-modifier shortcut (`⇧⌘M` vs `Ctrl+Shift+M`).
pub fn format_shift_shortcut(is_macos: bool, key: &str) -> String {
    if is_macos {
        format!("⇧⌘{key}")
    } else {
        format!("Ctrl+Shift+{key}")
    }
}

/// Primary-modifier shortcut for the current build target.
pub fn shortcut(key: &str) -> String {
    format_shortcut(cfg!(target_os = "macos"), key)
}

/// Shift + primary-modifier shortcut for the current build target.
pub fn shift_shortcut(key: &str) -> String {
    format_shift_shortcut(cfg!(target_os = "macos"), key)
}

/// Tooltip label with a trailing primary-modifier shortcut.
pub fn labeled_shortcut(label: &str, key: &str) -> String {
    format!("{label} ({})", shortcut(key))
}

/// Tooltip label with a trailing Shift + primary-modifier shortcut.
pub fn labeled_shift_shortcut(label: &str, key: &str) -> String {
    format!("{label} ({})", shift_shortcut(key))
}
