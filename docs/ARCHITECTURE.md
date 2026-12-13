# MarkType Architecture

## Layering & Feature Isolation

1. **Headless Core (`--no-default-features`)**:
   - `document`: Canonical UTF-8 buffer (`\n` normalized internally, original `LineEnding` tracked), `Selection`, time-grouped bounded Undo/Redo (`2,000` steps / `32 MiB`), UTF-16 helpers, CJK/ASCII word segmentation.
   - `markdown`: `pulldown-cmark` range discovery (`Syntax::parse`), recording exact source byte offsets without mutating user Markdown.
   - `projection`: Computes `LivePreview`, `Source`, and `Reading` views over immutable `Snapshot`s with exact bidirectional `source_to_visible` / `visible_to_source` mapping.
   - `editing`: Source-preserving editor commands, list/task/table/code single-undo transactions, smart input rules, and UTF-16 IME `PreeditStage` isolated from `Snapshot`.
   - `storage` / `session` / `search` / `preferences`: Bounded file I/O (rejects symlinks and `>32 MiB`), atomic temp-file save with SHA-256 external conflict check, ordered generation recovery checkpoints (`max 100 docs / 64 MiB`), regex/scope find-replace, and user preferences.
   - `export`: Standalone HTML5 (`export/html.rs`) and Markdown → Typst → PDF (`export/typst/`).

2. **Windows Native Crate (`crates/marktype-win`)**:
   - All `unsafe` Win32 FFI is isolated here (root crate sets `unsafe_code = "forbid"`).
   - Provides named-pipe single-instance IPC, HKCU file associations, COM `ICustomDestinationList` JumpList, and PNG/CF_DIB clipboard reading.

3. **GPUI Desktop Shell (`src/desktop/`, behind `desktop` feature)**:
   - Built on `gpui-kit = 0.12.0` with a thin semantic wrapper layer in `src/desktop/ui/`.
   - `canvas.rs` implements GPUI `EntityInputHandler` for native Windows IME composition and per-line `TextLayout` hit-testing.
   - `workbench.rs` coordinates multi-tab state, sidebar (`Outline` / `Files`), Find & Replace, Export/Settings modals, Command Palette (`Ctrl+P`), recovery timers, and three-tier feedback (`UiInlineNotice` / `UiToast` / `UiDialog`).
