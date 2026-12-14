//! Find and replace over canonical Markdown source.
//!
//! Supports case sensitivity, whole word, regular expressions (with `$1` captures),
//! and selection-scoped searches bound to an immutable baseline snapshot.

use crate::document::{Document, Selection, Snapshot, UndoGroup};
use regex::{Regex, RegexBuilder};
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Clone, Debug)]
pub struct SelectionScope {
    pub baseline: Snapshot,
    pub range: Range<usize>,
}

impl SelectionScope {
    pub fn is_valid_for(&self, doc: &Document) -> bool {
        std::sync::Arc::ptr_eq(&doc.snapshot().source, &self.baseline.source)
            && doc.revision() == self.baseline.revision
            && self.range.end <= doc.source().len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchResult {
    pub matches: Vec<Range<usize>>,
    pub error: Option<String>,
}

pub fn compile_pattern(query: &str, opts: SearchOptions) -> Result<Regex, String> {
    if query.is_empty() {
        return Err("Empty search query".into());
    }
    let mut pattern = if opts.regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    if opts.whole_word {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    RegexBuilder::new(&pattern)
        .case_insensitive(!opts.case_sensitive)
        .multi_line(true)
        .build()
        .map_err(|e| e.to_string())
}

fn clamp_scope(source: &str, scope: Option<&Range<usize>>) -> Range<usize> {
    let Some(r) = scope else {
        return 0..source.len();
    };
    let start = crate::document::clamp_to_char_boundary(source, r.start);
    let end = crate::document::clamp_to_char_boundary(source, r.end).max(start);
    start..end
}

pub fn find_matches(
    source: &str,
    query: &str,
    opts: SearchOptions,
    scope: Option<&Range<usize>>,
) -> SearchResult {
    if query.is_empty() {
        return SearchResult {
            matches: Vec::new(),
            error: None,
        };
    }
    let re = match compile_pattern(query, opts) {
        Ok(r) => r,
        Err(err) => {
            return SearchResult {
                matches: Vec::new(),
                error: Some(err),
            };
        }
    };
    let search_range = clamp_scope(source, scope);
    let slice = &source[search_range.clone()];
    let matches = re
        .find_iter(slice)
        .filter(|m| m.start() < m.end())
        .map(|m| (search_range.start + m.start())..(search_range.start + m.end()))
        .collect();
    SearchResult {
        matches,
        error: None,
    }
}

pub fn next_match_index(matches: &[Range<usize>], caret: usize, forward: bool) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    if forward {
        matches.iter().position(|m| m.start >= caret).or(Some(0))
    } else {
        matches
            .iter()
            .rposition(|m| m.end <= caret)
            .or_else(|| Some(matches.len() - 1))
    }
}

pub fn expand_replacement(re: &Regex, matched: &str, replacement: &str, is_regex: bool) -> String {
    if !is_regex {
        return replacement.to_owned();
    }
    re.replace(matched, replacement).into_owned()
}

/// Resolve a displayed match against the same text that was searched. In
/// particular, ^, $, and word boundaries must see the edges of the scope.
pub fn expand_scoped_match(
    re: &Regex,
    source: &str,
    scope: Option<&Range<usize>>,
    range: &Range<usize>,
    replacement: &str,
    is_regex: bool,
) -> Option<String> {
    let bounds = clamp_scope(source, scope);
    if range.is_empty()
        || range.start < bounds.start
        || range.end > bounds.end
        || source.get(range.clone()).is_none()
    {
        return None;
    }
    let start = range.start - bounds.start;
    let end = range.end - bounds.start;
    let caps = re.captures_at(&source[bounds], start)?;
    if caps.get(0)?.range() != (start..end) {
        return None;
    }
    let mut out = String::new();
    if is_regex {
        caps.expand(replacement, &mut out);
    } else {
        out.push_str(replacement);
    }
    Some(out)
}

/// Replace a single match range in `doc` as one undoable step.
pub fn replace_one(
    doc: &mut Document,
    match_range: Range<usize>,
    query: &str,
    replacement: &str,
    opts: SearchOptions,
    timestamp_ms: u64,
) -> Result<Range<usize>, String> {
    let re = compile_pattern(query, opts.clone())?;
    let source = doc.source();
    if match_range.start >= match_range.end
        || match_range.end > source.len()
        || !source.is_char_boundary(match_range.start)
        || !source.is_char_boundary(match_range.end)
    {
        return Err("Match range out of bounds".to_string());
    }
    let expanded = expand_scoped_match(&re, source, None, &match_range, replacement, opts.regex)
        .ok_or_else(|| "Match range no longer matches query".to_owned())?
        .replace("\r\n", "\n");
    let new_end = match_range.start + expanded.len();
    doc.replace(
        match_range.clone(),
        &expanded,
        Selection::caret(new_end),
        UndoGroup::None,
        timestamp_ms,
    )
    .map_err(|_| "Invalid range during replace".to_string())?;
    Ok(match_range.start..new_end)
}

/// Replace all matches (optionally bounded by scope) in a single undoable transaction.
pub fn replace_all(
    doc: &mut Document,
    query: &str,
    replacement: &str,
    opts: SearchOptions,
    scope: Option<&Range<usize>>,
    timestamp_ms: u64,
) -> Result<usize, String> {
    let re = compile_pattern(query, opts.clone())?;
    let Some((full_new, caret, count)) =
        replace_scoped_text(doc.source(), &re, replacement, opts.regex, scope)
    else {
        return Ok(0);
    };
    doc.replace_normalized_undoable(&full_new, Selection::caret(caret), timestamp_ms);
    Ok(count)
}

/// Returns the updated source, normalized caret and match count. Preserve
/// untouched bytes verbatim for the desktop source editor, including CRLF.
pub fn replace_scoped_text(
    source: &str,
    re: &Regex,
    replacement: &str,
    is_regex: bool,
    scope: Option<&Range<usize>>,
) -> Option<(String, usize, usize)> {
    let search_range = clamp_scope(source, scope);
    let slice = &source[search_range.clone()];

    let mut count = 0usize;
    let mut out = String::with_capacity(source.len());
    out.push_str(&source[..search_range.start]);
    let mut last = 0usize;
    if is_regex {
        for caps in re.captures_iter(slice) {
            let Some(m) = caps.get(0).filter(|m| !m.is_empty()) else {
                continue;
            };
            out.push_str(&slice[last..m.start()]);
            caps.expand(replacement, &mut out);
            last = m.end();
            count += 1;
        }
    } else {
        // Literal replacement never needs capture locations or expansion.
        for m in re.find_iter(slice).filter(|m| !m.is_empty()) {
            out.push_str(&slice[last..m.start()]);
            out.push_str(replacement);
            last = m.end();
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    out.push_str(&slice[last..]);
    let caret = out.len() - out[search_range.start..].matches("\r\n").count();
    out.push_str(&source[search_range.end..]);
    Some((out, caret, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_use_scope_boundaries_and_reject_stale_matches() {
        let src = "pre12\nok\n34";
        let scope = Some(&(3..8));
        let opts = SearchOptions {
            regex: true,
            ..Default::default()
        };
        let pattern = r"^(\d+)";
        let found = find_matches(src, pattern, opts.clone(), scope);
        let re = compile_pattern(pattern, opts).unwrap();
        assert_eq!(found.matches.len(), 1);
        assert_eq!(found.matches[0], 3..5);
        assert_eq!(
            expand_scoped_match(&re, src, scope, &found.matches[0], "[$1]", true).as_deref(),
            Some("[12]")
        );
        assert!(expand_scoped_match(&re, src, scope, &(3..4), "[$1]", true).is_none());
        assert!(expand_scoped_match(&re, src, scope, &(9..11), "[$1]", true).is_none());
        let (out, _, n) = replace_scoped_text(src, &re, "[$1]", true, scope).unwrap();
        assert_eq!(n, 1);
        assert_eq!(out, "pre[12]\nok\n34");
    }

    #[test]
    fn regex_replace_all_supports_captures_and_single_undo() {
        let mut doc = Document::new("item-1 item-2 item-3");
        let count = replace_all(
            &mut doc,
            r"item-(\d+)",
            "[$1]",
            SearchOptions {
                regex: true,
                ..SearchOptions::default()
            },
            None,
            100,
        )
        .unwrap();
        assert_eq!(count, 3);
        assert_eq!(doc.source(), "[1] [2] [3]");
        assert!(doc.undo());
        assert_eq!(doc.source(), "item-1 item-2 item-3");
    }

    #[test]
    fn replace_all_preserves_crlf_line_ending() {
        let mut doc = Document::new("alpha foo\r\nbeta foo\r\n");
        assert_eq!(doc.line_ending(), crate::document::LineEnding::Crlf);
        let count =
            replace_all(&mut doc, "foo", "bar", SearchOptions::default(), None, 100).unwrap();
        assert_eq!(count, 2);
        assert_eq!(doc.line_ending(), crate::document::LineEnding::Crlf);
        assert_eq!(doc.to_disk_string(), "alpha bar\r\nbeta bar\r\n");
    }

    #[test]
    fn invalid_regex_returns_error_without_panicking() {
        let res = find_matches(
            "hello",
            "[unclosed",
            SearchOptions {
                regex: true,
                ..SearchOptions::default()
            },
            None,
        );
        assert!(res.error.is_some());
        assert!(res.matches.is_empty());
    }

    #[test]
    fn selection_scope_rejects_different_document_with_same_revision() {
        let mut doc_a = Document::new("alpha beta");
        let _ = doc_a.replace(
            0..5,
            "ALPHA",
            Selection::caret(5),
            crate::document::UndoGroup::None,
            1,
        );
        let scope = SelectionScope {
            baseline: doc_a.snapshot(),
            range: 0..5,
        };
        assert!(scope.is_valid_for(&doc_a));

        let mut doc_b = Document::new("other text");
        let _ = doc_b.replace(
            0..5,
            "OTHER",
            Selection::caret(5),
            crate::document::UndoGroup::None,
            1,
        );
        assert_eq!(doc_a.revision(), doc_b.revision());
        assert!(!scope.is_valid_for(&doc_b));
    }

    #[test]
    fn context_dependent_regex_replace_one_and_replace_all_preserve_boundary_assertions() {
        let opts = SearchOptions {
            regex: true,
            case_sensitive: true,
            whole_word: false,
        };
        let query = r"\B(foo)\B";
        let mut doc = Document::new("xfooy foo afoob");
        let res = find_matches(doc.source(), query, opts.clone(), None);
        assert_eq!(res.matches.len(), 2);

        let r = replace_one(
            &mut doc,
            res.matches[0].clone(),
            query,
            "[$1]",
            opts.clone(),
            1,
        )
        .expect("context-dependent replace_one should succeed");
        assert_eq!(doc.source(), "x[foo]y foo afoob");
        assert_eq!(r, 1..6);

        let n = replace_all(&mut doc, query, "{$1}", opts, None, 2).unwrap();
        assert_eq!(n, 1);
        assert_eq!(doc.source(), "x[foo]y foo a{foo}b");

        let whole_opts = SearchOptions {
            regex: false,
            case_sensitive: true,
            whole_word: true,
        };
        let mut doc2 = Document::new("foo$bar $ baz");
        let res2 = find_matches(doc2.source(), "$", whole_opts.clone(), None);
        assert_eq!(res2.matches.len(), 1);
        replace_one(&mut doc2, res2.matches[0].clone(), "$", "#", whole_opts, 3)
            .expect("whole_word punctuation match between word chars should replace");
        assert_eq!(doc2.source(), "foo#bar $ baz");
    }

    #[test]
    #[allow(clippy::reversed_empty_ranges)]
    fn find_matches_clamps_inverted_or_mid_utf8_scope_without_panicking() {
        let source = "你好 world 世界";
        let bad_mid = source.find('好').unwrap() + 1;
        let inverted = 12..3;
        let res = find_matches(source, "world", SearchOptions::default(), Some(&inverted));
        assert!(res.matches.is_empty());

        let scope_mid = bad_mid..source.len();
        let res2 = find_matches(source, "world", SearchOptions::default(), Some(&scope_mid));
        assert_eq!(res2.matches.len(), 1);
    }
}
