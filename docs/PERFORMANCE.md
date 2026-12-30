# Editor performance and release size

## Standalone HTML with repeated images, 2026-12-30

The HTML exporter now reuses its body buffer when adding the page header and footer. On Windows x64, the median peak working set of the test process fell from 102.9 MiB to 41.3 MiB. All six outputs were byte-identical at 34,346,122 bytes.

The fixture contains 60 numbered level-two headings, each followed by a reference to the same 429,055-byte `docs/images/markdown-comparison.png`. A fresh process called `export_to_html_with_report` with the outline and local embedding enabled, then wrote the result to disk. The test used three alternating pairs of runs with Rust 1.100.1, unoptimized core builds, and no desktop window. Peak working set includes the process and file I/O. The desktop application's total memory use will differ.

## Windows x64 editing results, 2026-12-16

Both builds used Rust 1.100.1, the same release profile and the expanded benchmark below. The baseline was the local workspace before this round of changes. Each cell is the median of five run medians, alternating which build ran first.

| In-memory operation | Before | After |
| --- | ---: | ---: |
| Move to another paragraph, type and produce Markdown | 26.039 ms | 0.258 ms |
| Compose a Chinese character, commit and produce Markdown | 26.783 ms | 0.361 ms |
| Type in the same paragraph and sync the source editor | 0.572 ms | 0.155 ms |
| Type in the same heading and sync the source editor | 0.534 ms | 0.120 ms |
| Replace 16,000 literal matches | 2.514 ms | 1.928 ms |
| Initialize the visual and source editors | 29.619 ms | 28.859 ms |
| Find 500 visual matches | 0.216 ms | 0.213 ms |
| Locate a single edit in 1,912,960 bytes | 0.064 ms | 0.067 ms |

The two new cases start with a validated document and end when Markdown is available. They exclude source editor synchronization. The first edit after opening a file can still require a full parse. The ranges of the five runs overlapped for initialization, visual search and locating a single edit.

### First open of a long article

Each section contains a level-two heading and two paragraphs of Chinese prose. The last case adds bold text to one paragraph every ten sections. The baseline includes background file loading. Both builds ran the same fixture in alternating order over five pairs of runs.

| Prepare a new document | Before | After |
| --- | ---: | ---: |
| 246,640 bytes, 250 headings | 26.884 ms | 2.358 ms |
| 986,890 bytes, 1,000 headings | 117.095 ms | 10.031 ms |
| 988,590 bytes, 1,000 headings and 100 bold spans | 114.134 ms | 15.306 ms |

```powershell
cargo run --locked --release --no-default-features --example editor_perf -- --large-open
```

The timer starts with the file contents in memory and covers visual editor initialization, heading extraction and word counts. Each run warms up once and takes the median of five fresh documents. Disk access, window updates and painting are outside the measurement.

For articles of at least 16 KiB, the editor can construct plain paragraphs and ATX headings directly. It parses individual blocks with inline formatting through the Markdown reader. Context-dependent syntax, ambiguous line breaks or a high proportion of formatted blocks trigger a full parse. Editing and saving retain their validation checks.

On the desktop, documents with more than 64 top-level blocks use the window height to plan the first screen. The editor lays out nearby blocks with a scroll buffer and reserves space for the rest.

### Finding an open file from the sidebar

The sidebar first checks all open paths in memory. A direct match selects the existing writer without touching the filesystem. Previously, every nonmatching tab before the target could cause two calls to `canonicalize`.

| Open files, target last | Previous lookup | Exact path first |
| --- | ---: | ---: |
| 5 | 0.8902 ms | 0.0004 ms |
| 20 | 4.4320 ms | 0.0017 ms |
| 50 | 12.1024 ms | 0.0044 ms |
| 100 | 23.9194 ms | 0.0095 ms |

This separate Windows x64 microbenchmark used the first N sorted absolute paths of Rust files under `src` on a local drive. It compared the two lookup functions with `rustc -C opt-level=s`, alternating their order after one warm-up and taking the median of 31 samples. It excludes window updates and painting. Clicking a tab directly bypasses path lookup entirely.

For a single file selected from the sidebar, command palette or file picker, a background task checks aliases, reads the file, parses Markdown and prepares the outline and word count. A later selection supersedes any pending navigation. The current document stays visible until the result is ready, and the workbench checks for unsaved changes again before replacing a tab.

## Windows x64 results, 2026-12-14

The baseline uses the workspace immediately before these optimizations, including the earlier correctness fixes. Both revisions were built with Rust 1.100.1 and their respective release profiles. Each number is the median of five runs in alternating order after compilation had finished.

| In-memory operation | Before | After |
| --- | ---: | ---: |
| Initialize the visual and source editors | 32.089 ms | 27.185 ms |
| Insert a character in an isolated paragraph and sync Markdown | 22.363 ms | 0.577 ms |
| Insert a character in an ATX heading and sync Markdown | 23.988 ms | 0.532 ms |
| Find 500 visual matches | 0.384 ms | 0.208 ms |
| Locate a single edit in 1,912,960 bytes | 0.865 ms | 0.067 ms |
| Replace 16,000 literal matches | 3.759 ms | 2.501 ms |

The timing for continuous input applies to repeated typing in an eligible block. Moving to another block or changing document structure can require the full parser. The open measurement uses a warm process with the schema already initialized.

| Windows distribution | Before | After | Reduction |
| --- | ---: | ---: | ---: |
| Executable | 43.85 MiB | 29.38 MiB | 33.0% |
| Portable ZIP | 15.82 MiB | 10.87 MiB | 31.3% |
| Inno Setup installer | 12.29 MiB | 9.42 MiB | 23.4% |

## Reproduce the editor measurements

Run from the repository root with the pinned Rust toolchain.

```powershell
cargo run --locked --release --no-default-features --example editor_perf
```

The [benchmark](https://github.com/willimt/MarkType/blob/v0.8.0/examples/editor_perf.rs) generates a 59,780-byte Markdown document with 500 headings, 500 paragraphs, CJK text, bold spans and links. It also repeats that document 32 times for the byte comparison and literal replacement cases. It uses the same source editor as the desktop app, without opening a window or reading user files.

Each operation runs once before timing. The program prints the median of 9 document opens, 25 edits per typing case, 51 searches or byte comparisons, and 15 replacement passes. The paragraph-switching case visits a different paragraph on each edit. The IME case stages `p`, updates it to `pin` and commits `拼`. Window creation, painting, OS input handling and disk access are outside these measurements.

## Incremental word counts in v0.6.0

After a file opens, the editor updates word, character and CRLF counts over the edited range and its immediate boundaries. The daily counter reads the signed change for each tab. Switching tabs does not require rescanning the source for daily totals.

A Windows x64 microbenchmark compiled with `rustc --edition 2024 -C opt-level=s` repeated the line `MarkType 正文。a--b don't` with CRLF endings, then warmed the metrics cache. It timed 10,000 append/undo pairs, reading the metrics after each operation. The last column shows a separate full word count averaged over five scans of the same buffer.

| UTF-8 buffer size | Append or undo with cached counts | Full word count |
| --- | ---: | ---: |
| 1,048,560 bytes | 0.162 µs | 3.577 ms |
| 33,554,280 bytes | 0.868 µs | 133.179 ms |

These timings cover in-memory document operations only. They exclude Markdown parsing, UI painting and disk I/O. The regression test `incremental_counts_match_full_scan_on_insert_delete_undo_and_redo` compares edits across Unicode character boundaries, punctuation and line endings against fresh counts.

## What the editor caches

- Tabs share the immutable schema, commands and input rules. Each tab creates its own document, plugin state, selection, composition and history.
- Immutable document nodes remember successful schema checks. Replacing a node or changing its marks creates a fresh node that must pass validation.
- After a successful full Markdown round trip, the editor tracks block ranges and adjusts them when the caret moves to another block for editing. It can verify a single-line heading or paragraph locally if the other nodes and surrounding source bytes are unchanged. Ambiguous boundaries, reference definitions, structural edits and failed comparisons trigger full validation. IME composition keeps the previously verified Markdown available for this comparison.
- The visual editor reuses document positions and drag indices while scrolling through the same revision. Outlines with more than 64 visible headings build only the rows needed by the scrolling list.
- Source mode keeps line offsets through edits, undo and redo. It sums row heights in groups of 128 to skip offscreen lines, retaining the caret row. A display projection is built only for commands that need its ranges.
- The status bar, outline and saved-text comparison reuse results for the same revision. The saved baseline is replaced after a successful save, so undoing back to the saved content still clears the dirty indicator.

## Release build

```powershell
.\scripts\build.ps1 -Installer -NoPause
```

The Windows build uses size optimization, whole-program link-time optimization and stripped symbols. Markdown parsing, regex matching and byte scanning retain speed optimization. Release linking takes longer than with thin LTO. The development profile is unchanged.

The icon bundle includes GPUI's standard controls and the extra icons used by MarkType. When adding an icon outside the standard bundle, update the list and coverage test in [assets.rs](https://github.com/willimt/MarkType/blob/v0.8.0/src/desktop/assets.rs). The portable archive contains the executable, README, LICENSE and third-party notices. PowerShell 7 on modern .NET uses maximum Deflate compression, while Windows PowerShell 5.1 uses its highest available level.
