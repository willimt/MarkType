//! Locate the end of a Markdown link label or image caption in the original source.

/// A reference definition label and an angle-bracketed destination can
/// contain escaped delimiters, but neither can contain nested markup.
pub(super) fn unescaped(text: &str, delimiter: char) -> Option<usize> {
    let mut chars = text.char_indices();
    while let Some((i, ch)) = chars.next() {
        if ch == delimiter {
            return Some(i);
        }
        if ch == '\\' {
            chars.next()?;
        }
    }
    None
}

/// The last child event ends immediately before the closing bracket. For
/// a nested collapsed reference, pulldown-cmark excludes its final [] from
/// the child span, e.g. the image in [![alt][]](target).
pub(super) fn label_end(source: &str, child_end: usize) -> Option<usize> {
    let tail = source.get(child_end..)?;
    let tail = if source[..child_end].ends_with(['\r', '\n']) {
        // A final line break excludes indentation and blockquote prefixes
        // at the start of the line containing the closing bracket.
        tail.trim_start_matches([' ', '\t', '>'])
    } else {
        tail.strip_prefix("[]").unwrap_or(tail)
    };
    tail.starts_with(']').then_some(source.len() - tail.len())
}
