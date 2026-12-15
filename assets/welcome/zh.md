---
title: "MarkType — 落笔如诗，排版成章"
subtitle: "原生 Rust · GPUI 即时渲染 · Typst 出版级导出"
author: "MarkType"
lang: zh
---

# 欢迎使用 MarkType

**MarkType** 是一款本地优先的 Markdown 编辑器，适合长文写作与技术出版。在默认的**即时渲染**模式下，将光标移到某一行即可编辑 Markdown 标记，移开后就能看到排版效果。按 `Ctrl+Shift+M` 可切换到纯源码视图。

在空行输入 `/` 可打开插入菜单，选中文字可调出浮动格式栏。

> [!TIP]
> 按 `Ctrl+Shift+P` 或从左上角主菜单选择“导出 Typst PDF”，再按 `Alt+T` 打开模板库，比较各款样张。点击“使用此模板”，再点“页面预览”，即可查看这篇文稿的排版效果。

## 核心特性概览

| 模块 | 快捷键 | 能力说明 |
| :--- | :---: | :--- |
| 全局命令面板 | `Ctrl+P` | 切文档、开文件、跳大纲与切换工作区 |
| 工作区切换器 | `Ctrl+Alt+O` | Zed 风格模糊切换，按工作区记忆标签页 |
| 侧边栏 / 文档目录 | `Ctrl+\` / `Ctrl+Shift+L` | 可折叠文件树与可调宽右侧/左侧大纲 |
| 查找与替换 | `Ctrl+F` / `Ctrl+H` | 正则表达式（支持 `$1`）、选区范围与一步撤销 |
| 段落聚焦 / 打字机 | `F8` / `F9` | 专注当前段落或光标居中写作 |

## 数学公式与 Mermaid 图表

行内公式 $E = mc^2$ 与原生 2D 排版块级公式：

$$
\sum_{i=1}^{n} \frac{x_i^2}{\sqrt{n}} = \alpha + \beta
$$

```mermaid
flowchart LR
  A[Markdown 写作] --> B{导出选择}
  B -->|出版级文档| C[Typst PDF]
  B -->|离线分享| D[单文件 HTML]
```

## 待办与代码块

- [x] 纯 Rust + GPUI 原生绘制，单文件启动无 WebView 负担
- [x] 完整支持 Windows 中文输入法（IME）与剪贴板截图粘贴
- [ ] 在这里写下你的第一篇技术文章或论文笔记

```rust
fn main() {
    println!("Write clearly in Markdown, publish cleanly with Typst.");
}
```
