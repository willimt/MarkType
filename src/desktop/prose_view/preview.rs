//! Table column share estimator for responsive Markdown table layout.

use crate::rich_editor::model::Node;
use serde_json::Value;

/// Estimate the longest single-line visual width (in CJK-em units) of a table cell.
fn table_cell_visual_units(text: &str) -> f32 {
    text.split('\n')
        .map(|line| {
            line.trim()
                .chars()
                .map(|c| if c.is_ascii() { 0.58 } else { 1.0 })
                .sum::<f32>()
        })
        .fold(0.0_f32, f32::max)
}

/// Compute normalized column width shares (summing to `1.0`) from actual cell content.
pub(super) fn compute_table_col_shares(table: &Node) -> Vec<f32> {
    let mut col_max: Vec<f32> = Vec::new();
    for r in 0..table.child_count() {
        let row = table.child(r);
        let mut col_cursor = 0usize;
        for c in 0..row.child_count() {
            let cell = row.child(c);
            let colspan = cell
                .attrs()
                .get("colspan")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .max(1) as usize;
            let needed = col_cursor + colspan;
            if col_max.len() < needed {
                col_max.resize(needed, 0.0);
            }
            let units = table_cell_visual_units(&cell.text_content());
            if colspan == 1 {
                col_max[col_cursor] = col_max[col_cursor].max(units);
            } else {
                let per_col = units / (colspan as f32);
                for slot in &mut col_max[col_cursor..needed] {
                    *slot = slot.max(per_col);
                }
            }
            col_cursor = needed;
        }
    }
    if col_max.is_empty() {
        return Vec::new();
    }
    const MIN_WEIGHT: f32 = 4.5;
    const LINEAR_KNEE: f32 = 14.0;
    const MAX_RAW_UNITS: f32 = 48.0;
    let weights: Vec<f32> = col_max
        .into_iter()
        .map(|raw| {
            let capped = raw.min(MAX_RAW_UNITS);
            let shaped = if capped <= LINEAR_KNEE {
                capped
            } else {
                LINEAR_KNEE + (capped - LINEAR_KNEE).powf(0.78)
            };
            shaped.max(MIN_WEIGHT)
        })
        .collect();
    let total: f32 = weights.iter().sum();
    if total <= 0.0 {
        let eq = 1.0 / (weights.len() as f32);
        vec![eq; weights.len()]
    } else {
        weights.into_iter().map(|w| w / total).collect()
    }
}
