//! The editor and both exporters recognize the same LaTeX accents.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccentKind {
    Hat,
    Bar,
    Overline,
    Underline,
    Vec,
    Tilde,
    Dot,
    Ddot,
}

impl AccentKind {
    pub(crate) fn from_command(command: &str) -> Option<Self> {
        Some(match command {
            "hat" | "widehat" => Self::Hat,
            "bar" => Self::Bar,
            "overline" => Self::Overline,
            "underline" => Self::Underline,
            "vec" | "overrightarrow" => Self::Vec,
            "tilde" | "widetilde" => Self::Tilde,
            "dot" => Self::Dot,
            "ddot" => Self::Ddot,
            _ => return None,
        })
    }
}

/// Render the remainder as escaped text if a malformed expression is too deep.
pub(crate) const MAX_EXPORT_DEPTH: usize = 48;

/// Read a single TeX token or a balanced group. An escaped brace is a glyph.
pub(crate) fn argument(chars: &[char], mut i: usize) -> (&[char], usize) {
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() {
        return (&[], i);
    }
    if chars[i] == '\\' {
        let start = i;
        i += 1;
        while i < chars.len() && chars[i].is_ascii_alphabetic() {
            i += 1;
        }
        if i == start + 1 && i < chars.len() {
            i += 1;
        }
        return (&chars[start..i], i);
    }
    if chars[i] != '{' {
        return (&chars[i..i + 1], i + 1);
    }
    i += 1;
    let start = i;
    let mut depth = 1usize;
    while i < chars.len() && depth > 0 {
        if chars[i] == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        if chars[i] == '{' {
            depth += 1;
        } else if chars[i] == '}' {
            depth -= 1;
            if depth == 0 {
                return (&chars[start..i], i + 1);
            }
        }
        i += 1;
    }
    (&chars[start..i], i)
}
