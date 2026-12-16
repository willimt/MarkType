//! Compare visible cell text in both editing modes. Source-mode reordering
//! retains the original bytes, including formatting, references and escapes.

use crate::mv_core::markdown::{Table, options, table_cells};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::cmp::Ordering;

pub(super) fn column_text(source: &str, table: &Table, column: usize) -> Option<Vec<String>> {
    let raw = source.get(table.full.clone())?;
    if !raw.contains(['*', '_', '[', '\u{60}', '<', '&', '~', '\\', '$']) {
        return Some(
            table
                .rows
                .iter()
                .map(|range| {
                    table_cells(&source[range.clone()])
                        .into_iter()
                        .nth(column)
                        .map(|(_, text)| text)
                        .unwrap_or_default()
                })
                .collect(),
        );
    }
    // Parse in the original context: a reference definition may be outside
    // the table, and a cell starting with '#' is not a standalone heading.
    let mut keys = Vec::<String>::with_capacity(table.rows.len());
    let mut active = false;
    let mut capture = false;
    let mut index = 0;
    let mut images = 0;
    for (event, span) in Parser::new_ext(source, options()).into_offset_iter() {
        if !active {
            active = span == table.full && matches!(event, Event::Start(Tag::Table(_)));
            continue;
        }
        match event {
            Event::Start(Tag::TableRow) => {
                keys.push(String::new());
                index = 0;
            }
            Event::Start(Tag::TableCell) => {
                capture = !keys.is_empty() && index == column;
                index += 1;
            }
            Event::End(TagEnd::TableCell) => capture = false,
            Event::Start(Tag::Image { .. }) => images += 1,
            Event::End(TagEnd::Image) => images -= 1,
            Event::Text(s) | Event::Code(s) if capture && images == 0 => {
                keys.last_mut()?.push_str(&s)
            }
            Event::End(TagEnd::Table) => break,
            _ => {}
        }
    }
    (keys.len() == table.rows.len()).then_some(keys)
}

/// Exact base-ten ordering for identifiers, decimals and scientific notation.
/// No floating-point rounding or allocation proportional to an exponent.
struct Decimal {
    sign: i8,
    magnitude: i64,
    digits: String,
}

impl Decimal {
    fn parse(value: &str) -> Option<Self> {
        let sign = if value.starts_with('-') { -1 } else { 1 };
        let value = value.strip_prefix(['+', '-']).unwrap_or(value);
        let (mantissa, exponent) = match value.split_once(['e', 'E']) {
            Some((m, exp)) => (m, exp.parse::<i64>().ok()?),
            None => (value, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if whole.is_empty() && fraction.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let raw = [whole, fraction].concat();
        let significant = raw.trim_start_matches('0');
        if significant.is_empty() {
            return Some(Self {
                sign: 0,
                magnitude: 0,
                digits: String::new(),
            });
        }
        let leading = raw.len() - significant.len();
        let magnitude = exponent.checked_add(whole.len() as i64 - leading as i64)?;
        Some(Self {
            sign,
            magnitude,
            digits: significant.trim_end_matches('0').to_owned(),
        })
    }

    fn compare(&self, other: &Self) -> Ordering {
        self.sign.cmp(&other.sign).then_with(|| {
            let cmp = self
                .magnitude
                .cmp(&other.magnitude)
                .then_with(|| self.digits.cmp(&other.digits));
            if self.sign < 0 { cmp.reverse() } else { cmp }
        })
    }
}

/// Use one comparison rule for the entire column. Mixing numeric and lexical
/// pairwise comparisons is non-transitive ("9", "10", "1z") and can panic.
pub(crate) fn table_order(values: impl Iterator<Item = String>, descending: bool) -> Vec<usize> {
    let keys: Vec<_> = values
        .map(|s| {
            let text = s.trim().to_lowercase();
            let number = Decimal::parse(&text);
            (text, number)
        })
        .collect();
    let numeric = keys.iter().all(|(s, n)| s.is_empty() || n.is_some());
    let mut rows: Vec<_> = (0..keys.len()).collect();
    rows.sort_by(|&a, &b| {
        let (sa, na) = &keys[a];
        let (sb, nb) = &keys[b];
        if sa.is_empty() || sb.is_empty() {
            return sa.is_empty().cmp(&sb.is_empty());
        }
        let cmp = match (numeric, na, nb) {
            (true, Some(a), Some(b)) => a.compare(b),
            _ => sa.cmp(sb),
        };
        if descending { cmp.reverse() } else { cmp }
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mv_core::editing::Editor;

    #[test]
    fn preserves_formatting_and_sorts_by_visible_values_including_reference_links() {
        let first = "| item | value |\r\n| --- | --- |\r\n";
        let rows = [
            "| a | **12** |\r\n",
            "| b | [2][link] |\r\n",
            "| c | \u{60}3\u{60} |\r\n",
        ];
        let tail = "\r\n[link]: https://example.org\r\n";
        let original = format!("{first}{}{tail}", rows.concat());
        let mut editor = Editor::new(&original);
        editor.set_source_mode(true);
        assert!(editor.table_sort(0, 1, false).unwrap());
        assert_eq!(
            editor.document.source(),
            format!("{first}{}{}{}{tail}", rows[1], rows[2], rows[0])
        );
        editor.undo();
        assert_eq!(editor.document.source(), original);
    }

    #[test]
    fn nested_table_keeps_quote_prefix_and_final_line_ending() {
        let prefix = "> | A | B |\n> | - | - |\n";
        let mut editor = Editor::new(format!("{prefix}> | p | 20 |\n> | q | 3 |"));
        assert!(editor.table_sort(0, 1, false).unwrap());
        assert_eq!(
            editor.document.source(),
            format!("{prefix}> | q | 3 |\n> | p | 20 |")
        );
    }

    #[test]
    fn numeric_comparison_is_exact_stable_and_leaves_empty_cells_last() {
        let values = [
            "9007199254740993",
            "9007199254740992",
            "-.20",
            "+2e-1",
            "0.20",
            "",
            "-0",
            "0.0000",
            "-12345678901234567890123456789012345678901",
            "2e9000",
        ];
        let order = |desc| table_order(values.into_iter().map(str::to_owned), desc);
        assert_eq!(order(false), [8, 2, 6, 7, 3, 4, 1, 0, 9, 5]);
        assert_eq!(order(true), [9, 0, 1, 3, 4, 6, 7, 2, 8, 5]);
        assert_eq!(
            table_order(["9", "10", "1z"].into_iter().map(str::to_owned), false),
            [1, 2, 0]
        );
    }
}
