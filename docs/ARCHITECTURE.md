# MarkType Architecture

## Layering & Feature Isolation

1. **Headless Core (`--no-default-features`)**:
   - `document`: Canonical UTF-8 buffer (`\n` normalized internally, original `LineEnding` tracked), `Selection`, time-grouped bounded Undo/Redo (`2,000` steps / `32 MiB`), UTF-16 helpers, CJK/ASCII word segmentation.
   - `markdown`: `pulldown-cmark` range discovery (`Syntax::parse`), recording exact source byte offsets without mutating user Markdown.
   - `projection`: Computes `LivePreview`, `Source`, and `Reading` views over immutable `Snapshot`s with exact bidirectional `source_to_visible` / `visible_to_source` mapping.
   - `editing`, `prose_engine`, `rich_editor`: Source-preserving editor commands, structured block/table/task/link transactions, smart input rules, and UTF-16 IME `PreeditStage` isolated from `Snapshot`.
   - `storage` / `search` implement cancellable workspace scans, atomic saves with SHA-256 conflict detection, and scoped regex find/replace with a 32 MiB save limit after line-ending conversion.
   - `session` writes ordered recovery checkpoints per window. Up to 100 documents may contain 512 MiB of text in total, with a 64 MiB limit per document. Drafts over 64 KiB are stored by SHA-256 before the v2 manifest is committed. Small sessions retain the v1 format.
   - `preferences` / `updater` handle per-workspace tab sessions, resizable sidebar and TOC widths, SemVer and GitHub release parsing.
   - `export`: Standalone HTML5 (`export/html.rs`, `export/raw_html.rs`) and Markdown → Typst → PDF (`export/typst/`).

2. **Windows Native Crate (`crates/marktype-win`)**:
   - All `unsafe` Win32 FFI is isolated here (root crate sets `unsafe_code = "forbid"`).
   - Provides named-pipe single-instance IPC, HKCU file associations and installation lookup, COM `ICustomDestinationList` JumpList, PNG/CF_DIB and CF_HTML clipboard reading, and same-volume file moves that refuse to replace an existing destination.

3. **GPUI Desktop Shell (`src/desktop/`, behind `desktop` feature)**:
   - Built on `gpui-kit = 0.13.0` with a thin semantic wrapper layer in `src/desktop/ui/`.
   - `writer/` and `prose_view/` implement GPUI `EntityInputHandler` for native Windows IME composition, per-line `TextLayout` hit-testing, and interactive inline widgets (`math_preview`, `mermaid_preview`, `html_preview`, link popover, bubble menu).
   - `workbench.rs` and `workbench/{save,workspace,toc,palette,find}.rs` coordinate multi-tab state, paged folder navigation, workspace switching (`Ctrl+Alt+O`), outline, find and replace, export and settings, command palette (`Ctrl+P`), recovery and updates. Background searches share immutable match ranges with the active writer. The window checks tab, view, document revision and request identity before applying results.

## Dialog focus

The workbench mounts its own modal group. GPUI's `focus_trap` keeps root-level Tab actions inside it. When a focused control disappears, `on_focus_lost` returns focus to the group while the dialog stays open. Closing the dialog returns focus to the active writer.

To check this in a desktop build, open HTML export, toggle the table of contents, switch to PDF and press `Esc`. Repeat in the other direction after toggling the PDF cover. One press should close the dialog and typing should edit the original selection. In each direction, also check that `Tab` and `Shift+Tab` stay inside the dialog before closing it.

## Writing and publishing

- `workbench/toolbox.rs` supplies commands for the tools dialog and command palette. `writing/` handles section metrics and Markdown-aware typography. The source document maintains exact word counts and CRLF counts across edits, undo and redo. Only the daily net change is written to the counter file.
- `workbench/knowledge/` searches a snapshot of edited buffers and workspace files. The dock and floating panel retain the search query and filters. Switching documents or workspaces invalidates stale requests. The dock shows at most 80 matches and links to the full results. Rename previews use source byte ranges, verify document revisions and disk hashes again before committing, and attempt rollback after failures. Changes spanning multiple files cannot be atomic across a process or system crash.
- `workbench/revisions.rs` stores SHA-256 verified local text versions outside the workspace. Restoring a version edits the buffer and pauses automatic saves on that tab. The source and visual undo histories both carry the restore marker. Only undoing the restore or saving explicitly resumes automatic writes. Recovered drafts also require a manual save. `writer/folding.rs` hides ranges in the canvas without editing the document. `workbench/toc/reorder.rs` moves complete sections using the original Markdown.
- `workbench/image_drop.rs` owns the in-memory upload queue. The editor records a source insertion point or retains the original immutable block. An upload can insert automatically only in the same active editing session, at a verified target. Uncertain results remain available for manual insertion. Pending uploads add no placeholder text to saved files, recovery snapshots or exports.
- `workbench/image_tools/` groups references by source, processes copies, and applies changed destinations in one edit. An archive scan protects disk references and open buffers before moving managed images into the workspace archive.
- `export/publish/` prepares temporary per-chapter resources, checks links and formula structure, and writes portable ZIP archives. `workbench/publish.rs` owns the job tokens and the merged manuscript shared by preview and export. Fetching remote assets requires an explicit choice.

## Concurrent windows and recovery

- Document saves stage and sync the replacement beside the destination. A hash of the canonical parent and file name selects one of 256 lock files under the user's temporary directory. Writers sharing this directory hold the same lock from the final snapshot check through the rename. An external editor can still write during this interval.
- Preferences use a separate lock beside `preferences.json`. Each window compares its local state with its last successful save, then merges the changes into the latest file. Shortcuts are merged by action and workspace sessions by path. A malformed preferences file is left intact and reported in the UI.
- Automatic update checks reserve the attempt timestamp under the preferences lock before starting network I/O. The last successful check has a separate timestamp. A manual check can start during the 12-hour automatic cooldown.
- Local image pastes into unsaved drafts store original image files under `recovery/draft-images` in app data. A draft manifest contains relative file paths. Markdown URLs encode reserved characters. The writer keeps the pending paths after Save As so that redo can display and later migrate an image absent from the saved revision. Recovery imports older temporary assets when they are still available. Images can be shared by multiple drafts, so saving a document leaves the recovery copy in place.
- Open tabs, remembered workspace tabs and recovery documents share one limit. Switching workspaces preserves dirty tabs and reserves a remaining slot for the previously active document.

## Publishing

- After the native file dialog closes, the workbench checks the export path against the original source and the current window's open documents before starting a background write.
- HTML resolves relative Markdown and raw HTML links from the source directory to the export directory. When a relative path cannot be formed, the report warns about unchanged links. It does not insert absolute local paths.
- The HTML dialog, browser, clipboard and file outputs share one theme resolver. Each window owns its latest temporary browser preview. The standalone reader embeds `export/reader.css`, uses native navigation and disclosure controls, and embeds each rendered Mermaid SVG as an image so marker IDs stay local to the diagram.
- Both the Markdown bundle and HTML export allow 256 MiB of local image data. The bundle charges each stored file once. HTML counts each embedded copy before Base64 encoding. Images over the budget follow the same warning and fallback rules as those over 8 MiB individually.
- Typst requires `{{BODY}}` for both standalone and directory templates. The desktop passes the UI language to the built-in templates. Compiler warnings contribute to the export warning count.
- The Windows desktop checks the current user's Inno Setup installation path against the executable. Keep the AppId in `packaging/windows/setup.iss` synchronized with `crates/marktype-win/src/installation.rs`. Packaging checks the program version and the inclusion of `README.md`, `LICENSE` and `THIRD_PARTY_NOTICES.md` in both distributions.
