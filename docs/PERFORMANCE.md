# Editor performance and release size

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

The [benchmark](../examples/editor_perf.rs) generates a 59,780-byte Markdown document with 500 headings, 500 paragraphs, CJK text, bold spans and links. It also repeats that document 32 times for the byte comparison and literal replacement cases. It uses the same source editor as the desktop app, without opening a window or reading user files.

Each operation runs once before timing. The program prints the median of 9 document opens, 25 edits per location, 51 searches or byte comparisons, and 15 replacement passes. Compare the same fixture on both builds. To limit bias from machine load, alternate which executable runs first. Window creation, painting, file access and the first edit in a new block are outside the steady-state typing measurement.

## What the editor caches

- Tabs share the immutable schema, commands and input rules. Each tab creates its own document, plugin state, selection, composition and history.
- After a successful full Markdown round trip, the editor can verify an isolated single-line heading or paragraph locally. It checks the other nodes and the surrounding source bytes. Ambiguous boundaries, reference definitions, structural edits and failed comparisons trigger full validation.
- Source mode keeps line offsets through edits, undo and redo. It sums row heights in groups of 128 to skip offscreen lines, retaining the caret row. A display projection is built only for commands that need its ranges.
- The status bar, outline and saved-text comparison reuse results for the same revision. The saved baseline is replaced after a successful save, so undoing back to the saved content still clears the dirty indicator.

## Release build

```powershell
.\scripts\build.ps1 -Installer -NoPause
```

The Windows build uses size optimization, whole-program link-time optimization and stripped symbols. Markdown parsing, regex matching and byte scanning retain speed optimization. Release linking takes longer than with thin LTO. The development profile is unchanged.

The icon bundle includes GPUI's standard controls and the extra icons used by MarkType. When adding an icon outside the standard bundle, update the list and coverage test in [assets.rs](../src/desktop/assets.rs). The portable archive contains the executable, README, LICENSE and third-party notices. PowerShell 7 on modern .NET uses maximum Deflate compression, while Windows PowerShell 5.1 uses its highest available level.
