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
    if std::env::args().any(|arg| arg == "--large-open") {
        return large_open();
    }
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
    // Warm up each edit location before measuring consecutive keystrokes.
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
    // Visit untouched paragraphs in reverse order to keep earlier positions valid.
    let mut paragraphs = Vec::new();
    let mut pos = 0;
    for block in prose.doc().content() {
        if block.ty().name() == "paragraph" {
            paragraphs.push(pos + 2);
        }
        pos += block.node_size();
    }
    let mut targets = paragraphs.into_iter().rev().skip(1).step_by(18);
    measure("Change paragraph + edit", 25, || {
        let pos = targets.next().unwrap();
        assert!(prose.set_text_selection(pos, pos));
        assert!(prose.insert_text("a"));
        black_box(prose.markdown());
    });
    measure("Chinese IME + Markdown", 25, || {
        prose.set_preedit("p");
        prose.set_preedit("pin");
        assert!(prose.commit_preedit("拼"));
        black_box(prose.markdown());
    });
    assert_eq!(prose.markdown().matches('拼').count(), 26);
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

/// File worker preparation with the document already read into memory.
fn large_open() {
    use mv_core::document::count_document_stats;
    let paragraph = "傍晚的河面渐渐平静，岸边的树影映在水中。我们沿着堤岸向北走，穿过小桥和一片芦苇，在旧码头旁记下今天的水位。".repeat(3);
    for (sections, formatted) in [(250, false), (1000, false), (1000, true)] {
        let mut source = String::new();
        for i in 0..sections {
            let note = if formatted && i % 10 == 0 {
                " **观测记录**"
            } else {
                ""
            };
            source.push_str(&format!(
                "## 第 {i} 节 河岸手记\n\n{paragraph}{note}\n\n{paragraph}\n\n"
            ));
        }
        println!(
            "{} bytes, {sections} headings, formatted={formatted}",
            source.len()
        );
        let mut times = Vec::new();
        for i in 0..6 {
            let start = Instant::now();
            let prose = ProseEngine::from_markdown(black_box(&source));
            let headings = prose.headings();
            black_box(count_document_stats(&source));
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            assert!(prose.load_error().is_none());
            assert_eq!(headings.len(), sections);
            assert_eq!(prose.doc().child_count(), sections * 3);
            if i > 0 {
                times.push(elapsed);
            }
        }
        times.sort_by(f64::total_cmp);
        println!("Prepare document         median {:9.3} ms  n=5", times[2]);
    }
}
