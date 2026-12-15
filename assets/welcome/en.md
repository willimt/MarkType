---
title: "MarkType — From draft to print"
subtitle: "Write in Markdown and publish with Typst"
author: "MarkType"
lang: en
---

# Welcome to MarkType

**MarkType** is a local-first Markdown editor for long-form writing and technical documents. In **Live Preview**, move the cursor to a line to edit its Markdown. Move away to see the formatting. Press `Ctrl+Shift+M` to switch to Source Mode.

Type `/` on a blank line to open the insert menu, or select text to bring up the formatting toolbar.

> [!TIP]
> Press `Ctrl+Shift+P` or choose **Export Typst PDF** from the main menu. Then press `Alt+T` to compare samples in the template library. Choose **Use template**, then **Page preview** to see how this document will look.

## Keyboard shortcuts

| Feature | Shortcut | What you can do |
| :--- | :---: | :--- |
| Command palette | `Ctrl+P` | Open a file, switch tabs or jump to a heading |
| Workspace switcher | `Ctrl+Alt+O` | Find a workspace by name and restore its tabs |
| Sidebar / Outline | `Ctrl+\` / `Ctrl+Shift+L` | Browse files or navigate by heading |
| Find / Replace | `Ctrl+F` / `Ctrl+H` | Search a selection or use regex capture groups like `$1` |
| Paragraph focus / Typewriter mode | `F8` / `F9` | Highlight the current paragraph or keep the cursor centered |

## Equations and Mermaid diagrams

Use inline math for a short expression like $E = mc^2$. Give longer equations a line of their own.

$$
\sum_{i=1}^{n} \frac{x_i^2}{\sqrt{n}} = \alpha + \beta
$$

```mermaid
flowchart LR
  A[Write in Markdown] --> B{Choose a format}
  B -->|Print| C[Typst PDF]
  B -->|Share offline| D[Single HTML file]
```

## Task lists and code blocks

- [x] Open the welcome document in Live Preview
- [ ] Paste a screenshot from the clipboard
- [ ] Draft your first article or research note

```rust
fn main() {
    println!("Write clearly in Markdown, publish cleanly with Typst.");
}
```
