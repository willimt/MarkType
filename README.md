<div align="center">
  <img src="assets/icons/marktype.svg" width="84" height="84" alt="MarkType Logo" />
  <h1>MarkType</h1>
  <p><strong>原生本地优先的 Rust &amp; GPUI Markdown 写作与出版级排版工作台</strong></p>
  <p>
    <a href="https://github.com/willimt/MarkType/releases/latest">
      <img src="https://img.shields.io/github/v/release/willimt/MarkType?style=flat-square&color=366D6B&label=Release" alt="Latest Release" />
    </a>
    <img src="https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust" alt="Rust 1.100+" />
    <img src="https://img.shields.io/badge/Edition-2024-informational?style=flat-square" alt="Rust Edition 2024" />
    <img src="https://img.shields.io/badge/UI-GPUI%20Kit%200.13-2A6B5F?style=flat-square" alt="GPUI Kit 0.13" />
    <img src="https://img.shields.io/badge/unsafe__code-forbid-success?style=flat-square" alt="unsafe_code forbid" />
    <img src="https://img.shields.io/badge/License-MIT-blue?style=flat-square" alt="License MIT" />
  </p>
  <p>
    <i>结构化即时渲染 · Zed 风格工作区切换 · 原生 2D 数学公式与 Mermaid 矢量图 · 一键导出 Typst PDF &amp; 离线 HTML5</i>
  </p>
</div>

<p align="center">
  <img src="docs/images/workbench-overview.svg" alt="MarkType 工作台全景" width="100%" />
</p>

---

## 核心优势

| 亮点 | MarkType 的设计取舍 |
| --- | --- |
| **原生极速 & 零 `unsafe` 核心** | 纯 Rust 2024 + GPU 加速 GPUI 桌面渲染；核心层强制 `unsafe_code = "forbid"`，系统调用隔离于独立 crate，无浏览器壳体与遥测开销。 |
| **三视图编辑** | 在 **即时渲染 / 纯源码 / 只读阅读** 间切换。未编辑的块尽量沿用原文，支持 YAML、TOML Frontmatter 和原始 HTML。 |
| **Zed 级多项目工作区体验** | `Ctrl+Alt+O` 瞬时模糊切换工作区，两键来回跳；按工作区记忆各自标签页与激活文档，切换时自动保留所有未保存草稿。 |
| **PDF 与 HTML 导出** | 支持原生 2D 公式与 Mermaid 矢量图，可导出 **Typst PDF** 与 **离线单文件 HTML5**。PDF 模板库提供 6 套双语样张和自定义模板。 |

---

## 专注写作与技术排版

<p align="center">
  <img src="docs/images/editor-rich-blocks.svg" alt="三视图切换与技术排版能力" width="100%" />
</p>

- **三视图瞬时切换**：即时渲染（所见即所得）、纯源码（`Ctrl+Shift+M`）、防误触只读阅读（`Ctrl+Shift+R`，支持 `PgUp`/`PgDn` 翻页）。
- **技术内容原生支持**：`syntect` 多语言高亮、行列可交互 GFM 表格（自动/均分列宽）、GitHub Callouts、原生 **2D LaTeX 公式**与随主题变色的 **Mermaid SVG 矢量图**。
- **高效链接与本地图片**：即时模式下单击链接弹出 `打开 / 复制 / 编辑 / 移除` 气泡，`Ctrl+Click` 或阅读态单击直达网址、本地文档、文件夹或 `#标题` 锚点；支持 `Ctrl+V` 剪贴板截图直接落盘 `assets/`。
- **沉浸与精准检索**：段落聚焦（`F8`）、打字机居中（`F9`）、大小写/全词/正则/选区范围查找替换（`Ctrl+F` / `Ctrl+H`）。

---

## Zed 风格工作区与高效导航

<p align="center">
  <img src="docs/images/workspace-and-navigation.svg" alt="Zed 风格工作区切换与极速导航" width="100%" />
</p>

- **极速工作区切换器（`Ctrl+Alt+O`）**：支持名称优先的模糊与路径搜索，默认预选上一工作区实现两键来回切换；也可通过侧边栏顶部工作区胶囊、主菜单（`≡`）或命令面板直达。
- **工作区会话**会记忆最多 100 个已保存的标签和当前文档。切换时保留未保存的编辑，若剩余位置不足，优先恢复当前文档。
- **工作区索引**在后台扫描，侧栏分批显示。使用 `Ctrl+P` 可以查找已索引但尚未在侧栏展开的文档。
- **大文档搜索**在后台运行。替换时会检查正则展开和换行转换后的文档大小，超过 32 MiB 保存限制时会取消替换并保留原文。
- **源码与编码**默认保留文件的 LF 或 CRLF 换行风格。保存时使用 UTF-8 并移除 BOM。即时编辑会重新生成改动过的块，例如 Setext 标题可能改写为 ATX 标题。需要精确保留标记形式时请使用源码模式。
- **自由布局与宽度记忆**：左侧工作区栏支持拖拽调宽（`180–420 px`，双击恢复）；文档大纲（`Ctrl+Shift+L`）**默认停靠右侧**并支持一键切换左右侧、窄屏悬浮与拖拽调宽。
- **全局命令面板（`Ctrl+P`）**：统一完成命令执行、跨标签切换、标题大纲跳转与直接切换最近工作区。

---

## 纸感主题画廊与出版级导出

<p align="center">
  <img src="docs/images/publishing-and-themes.svg" alt="12 套双色主题与出版级导出引擎" width="100%" />
</p>

- **12 套双色主题 + 自定义 TOML**：内置 6 大配色家族（**原纸 Paper** · **羊皮纸 Parchment** · **樱粉 Sakura** · **青瓷 Celadon** · **松林 Forest** · **钴蓝 Cobalt**），每套均提供浅/深双配色且支持跟随系统切换与自定义 `.toml` 主题、独立字体与字号缩放。
- **Typst PDF 导出**（`Ctrl+Shift+P`）支持逐页预览、紧凑排版、双面装订、代码行号、图表与公式交叉引用。文档可以用 YAML 指定排版选项。
- **离线单文件 HTML5（`Ctrl+Shift+E`）**：内嵌主题 CSS、高亮代码块、原生 MathML 公式、SVG 图表、折叠目录与可选 Base64 本地图片打包。

---

## 选一套适合内容的 PDF 模板

按 `Ctrl+Shift+P` 后点击「选择模板」或按 `Alt+T`。六套内置模板都能离线查看封面与正文。点击样张可以放大，按 `Esc` 返回，确认「使用此模板」后再用「页面预览」查看自己的文档。

![六套模板的实际首页，依次为现代技术文档、正式规格书、简洁汇报、墨韵随笔、学术论文、自然手记](docs/template-gallery.png)

- **创建副本**　选择内置模板，点击「基于此模板新建」，填写名称，选择强调色和默认的封面、目录设置。创建后可直接预览或继续编辑。
- **导入本地模板**　选择含一个 `{{BODY}}` 的独立 `.typ` 文件，或选择模板包内的 `template.json`。仅导入清单和入口文件。请使用可信来源的模板。
- **保存默认模板**　在「设置 → 导出」中进入同一个模板库，点击「设为默认模板」。导出窗口中的选择只影响本次任务。

生成 PDF、预览当前文档和自定义示例需要 Typst CLI。没有安装 Typst 也能浏览内置样张及导出 `.typ` 源码。详见 [PDF 排版、自定义模板和示例](docs/PDF_EXPORT.md)。

---

## 性能基准与安全架构

<p align="center">
  <img src="docs/images/performance-and-architecture.svg" alt="编辑性能基准与零 unsafe 分层架构" width="100%" />
</p>

- **毫秒级编辑与体积优化**：依托源码行索引缓存，孤立段落与 ATX 标题连续输入同步耗时分别从 `22.36 ms / 23.99 ms` 降至 **`0.58 ms / 0.53 ms`**（约 **40× 提速**）；`1.9 MiB` 大文档定位仅 **`0.067 ms`**；Release 产物精简至 **`29.38 MiB`**（`-33.0%`）。详见 [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md)。
- **保存与恢复**使用原子替换和 SHA-256 冲突检测。MarkType 的多个窗口会在提交同一文档前加锁，其他编辑器可能不遵循这把锁。草稿图片存放在应用数据的 `recovery/draft-images` 目录，保存时会将引用的图片复制到文档目录。恢复日志按间隔异步写入，异常退出时最近的编辑可能尚未记录。
- **恢复容量和降级**　每个恢复会话最多记录 100 篇文档，每篇正文最多 64 MiB，合计最多 512 MiB。v0.3.2 起，超过 64 KiB 的正文会单独保存。旧版无法直接读取含这类正文的新格式会话，降级前请先将所有未保存文档存为文件。
- **Windows 原生集成**：提供单实例命名管道转发、`.md`/`.markdown` 当前用户文件关联、任务栏 JumpList 最近文档与 `CF_DIB`/PNG 剪贴板截图写入。

<details>
<summary>目录结构概览（点击展开）</summary>

```text
MarkType/
├── assets/
│   ├── icons/                 # 应用图标 (marktype.svg / .ico) 与编辑器 SVG 图标集
│   ├── template-samples/      # 中英文示例文稿与离线样张
│   └── templates/             # 六套 Typst 模板及共享排版规则
├── crates/marktype-win/       # Windows Win32 原生集成隔离 crate
├── docs/
│   ├── ARCHITECTURE.md        # 分层架构说明
│   ├── PDF_EXPORT.md          # 排版选项与模板制作指南
│   ├── PERFORMANCE.md         # 编辑性能与发布体积基准说明
│   └── images/                # README 图文展示插图 (5 张高分辨率 SVG)
├── examples/
│   ├── editor_perf.rs         # 无界面核心编辑性能基准程序
│   └── render_template_samples.rs  # 重新渲染模板库样张
├── locales/                   # 简体中文 (zh-CN.yml) 与英文 (en.yml) 本地化词条
├── packaging/windows/         # Inno Setup 安装脚本与 Windows 资源清单 (marktype.rc)
├── scripts/                   # 构建、便携包、安装包与质量门禁脚本
├── tests/                     # 出版导出与编辑器回归测试套件
└── src/
    ├── document.rs / editing.rs / projection.rs / markdown.rs / search.rs / updater.rs
    ├── prose_engine/          # 结构化文本块与选区事务引擎
    ├── rich_editor/           # 表格与扩展节点模型
    ├── export/                # Typst PDF、单文件 HTML5 与原始 HTML 处理
    └── desktop/               # GPUI 工作台、writer/prose_view、工作区切换器、主题、设置与在线更新
```

</details>

---

## 下载安装与在线更新

前往 [**GitHub Releases**](https://github.com/willimt/MarkType/releases/latest) 下载最新版 **Windows x64** 发行包（均附 `.sha256` 校验文件）：

| 分发形态 | 文件名 | 适用场景 |
| --- | --- | --- |
| **安装版** | `MarkType-windows-x64-setup.exe` | Inno Setup 安装向导，支持开始菜单、桌面快捷方式与 `.md` / `.markdown` 双击关联 |
| **便携版** | `MarkType-windows-x64.zip` | 解压即用，包含 `marktype.exe` 与文档说明，不写入系统安装目录 |

> **应用内在线更新**可在 **设置 → 应用更新** 或主菜单中手动触发。启动自动检查每 12 小时最多尝试一次，失败也会计入间隔，随时可以手动重试。下载后会校验 SHA-256。当前程序路径与本用户的 MarkType 安装记录一致时使用安装包升级，否则按便携版替换程序。

---

## 常用快捷键

| 功能 | 快捷键 (Windows) | 说明 |
| --- | --- | --- |
| **工作区切换器** | `Ctrl+Alt+O` | Zed 风格模糊搜索、两键来回切、按工作区恢复标签页 |
| 打开文件夹 | `Ctrl+Shift+O` | 选择本地目录并加入最近工作区历史 |
| 新建 / 打开 / 保存 | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` | 多标签并行编辑，支持 `Ctrl+Alt+S` 全部保存 |
| 全局命令面板 | `Ctrl+P` | 搜命令、切文档、跳标题大纲、直达工作区 |
| 侧边栏 / 文档目录 | `Ctrl+\` / `Ctrl+Shift+L` | 折叠工作区侧栏，或展开/收起右侧/左侧/悬浮目录 |
| 源码 / 阅读模式 | `Ctrl+Shift+M` / `Ctrl+Shift+R` | 在即时渲染、纯源码与只读阅读间无缝切换 |
| 查找与替换 | `Ctrl+F` / `Ctrl+H` | 大小写、全词、正则表达式与跨行选区范围替换 |
| 链接编辑 / 直达打开 | `Ctrl+K` / `Ctrl+Click` | 编辑链接，或打开网址、本地路径与 `#标题` 锚点 |
| 阅读翻页 / 跳转 | `PgUp` / `PgDn` / `Ctrl+Home` / `Ctrl+End` | 只读模式下快速翻页或直达首尾 |
| 导出 Typst PDF / HTML | `Ctrl+Shift+P` / `Ctrl+Shift+E` | 打开出版级导出配置弹窗 |
| 段落聚焦 / 打字机 | `F8` / `F9` | 高亮当前段落、光标垂直居中 |
| 偏好设置 / 快捷键速查 | `Ctrl+,` / `Ctrl+/` | 支持录制自定义组合键，`Esc` 逐层收起浮层 |

---

## 自定义扩展与本地开发

- **自定义扩展目录**：在 **设置 → 外观 / 导出** 一键打开对应本地目录，放入 `.toml` 主题文件，或包含 `{{BODY}}` 的 `.typ` 模板（及带 `template.json` 清单的子目录）即可自动加载。
- **环境要求**：Rust [`1.100.1`](rust-toolchain.toml)（Edition `2024`）；如需本地编译 PDF 请安装 [`typst`](https://typst.app/) 并加入 `PATH`（或设置 `MARKTYPE_TYPST_BIN`）；打包安装程序需 **Inno Setup 6**。

```powershell
# 1. 隔离沙盒预览（不读写个人配置、近期工作区与恢复草稿）
cargo run --locked -- --preview

# 2. 全套本地质量门禁（fmt / clippy -D warnings / headless 核心测试 / 全工作区测试）
.\scripts\check.ps1

# 3. 复现无界面核心编辑性能基准测试
cargo run --locked --release --no-default-features --example editor_perf

# 4. 构建 Release 可执行文件（或带门禁生成便携版 ZIP 与 Windows 安装包）
.\build.bat
.\scripts\build.ps1 -Check -Installer -NoPause
```

---

## 许可证与技术文档

- 本项目采用 [MIT 许可证](LICENSE)。便携包和安装包均包含 `LICENSE` 与 [第三方声明](THIRD_PARTY_NOTICES.md)。
- 延伸阅读：[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)（分层架构与模块职责） · [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md)（性能基准与体积优化细则）。
