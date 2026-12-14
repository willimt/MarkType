//! Run with cargo run --release --no-default-features --example editor_perf.
//! This isolates editor work from rendering, disk access and window-system noise.
#[path = "../src/mv_core/mod.rs"]
mod mv_core;

use marktype::prose_engine::ProseEngine;
use marktype::search::{SearchOptions, compile_pattern, replace_scoped_text};
use mv_core::{document::changed_span, editing::Editor};
use std::{hint::black_box, time::Instant};

fn measure(label: &str, n: usize, mut work: impl FnMut()) {
    work();
    let mut times = Vec::with_capacity(n);
    for _ in 0..n {
        let start = Instant::now();
        work();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    println!("{label:24} median {:9.3} ms  n={n}", times[n / 2]);
}

fn main() {
    let mut source = String::new();
    for i in 0..500 {
        source.push_str(&format!(
            "## Section {i}\n\n编辑器性能测试 **important** words and [links](https://example.org/{i}). More text for editing.\n\n"
        ));
    }
    println!("Fixture {} bytes, 1000 blocks", source.len());
    measure("Open prose and source", 9, || {
        black_box((ProseEngine::from_markdown(&source), Editor::new(&source)));
    });
    let mut prose = ProseEngine::from_markdown(&source);
    let mut editor = Editor::new(&source);
    // Warm-up round validates the complete document at each edit location.
    for (name, block) in [("Heading edit and sync", 0), ("Paragraph edit and sync", 1)] {
        let pos = if block == 0 {
            2
        } else {
            prose.doc().child(0).node_size() + 2
        };
        assert!(prose.set_text_selection(pos, pos));
        measure(name, 25, || {
            assert!(prose.insert_text("a"));
            let md = prose.to_markdown();
            let (start, old_end, new_end) = changed_span(editor.document.source(), &md);
            assert!(
                editor
                    .document
                    .replace(start..old_end, &md[start..new_end])
                    .unwrap()
            );
            editor.reproject();
            black_box(editor.document.source());
        });
        assert_eq!(editor.document.source(), prose.to_markdown());
    }
    let opts = SearchOptions::default();
    measure("Visual search", 51, || {
        let found = prose
            .find_visual_matches(&opts, false, "important")
            .unwrap();
        assert_eq!(black_box(found).len(), 500);
    });
    let large = source.repeat(32);
    let mut changed = large.clone();
    changed.insert(3, 'X');
    println!("Large fixture {} bytes", large.len());
    measure("Locate single edit", 51, || {
        assert_eq!(
            changed_span(black_box(&large), black_box(&changed)),
            (3, 3, 4)
        );
    });
    let pattern = compile_pattern("important", opts).unwrap();
    measure("Replace 16000 literals", 15, || {
        let result = replace_scoped_text(&large, &pattern, "text", false, None).unwrap();
        assert_eq!(black_box(result).2, 16000);
    });
}
