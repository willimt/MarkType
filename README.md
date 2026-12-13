<div align="center">
  <img src="assets/icons/marktype.svg" width="80" height="80" alt="MarkType Logo" />
  <h1>MarkType</h1>
  <p><strong>原生本地优先的 Rust &amp; GPUI Markdown 写作与出版级排版工作台</strong></p>
  <p>
    <img src="https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust" alt="Rust 1.100+" />
    <img src="https://img.shields.io/badge/Edition-2024-informational?style=flat-square" alt="Rust Edition 2024" />
    <img src="https://img.shields.io/badge/UI-GPUI%20Kit%200.13-2A6B5F?style=flat-square" alt="GPUI Kit 0.13" />
    <img src="https://img.shields.io/badge/unsafe__code-forbid-success?style=flat-square" alt="unsafe_code forbid" />
    <img src="https://img.shields.io/badge/License-MIT-blue?style=flat-square" alt="License MIT" />
  </p>
  <p>
    <i>结构化即时渲染 · 原生 2D 数学公式与 Mermaid 矢量图 · 一键导出 Typst PDF &amp; 离线 HTML5</i>
  </p>
</div>

<p align="center">
  <img src="docs/images/workbench-overview.svg" alt="MarkType Workbench Overview" width="100%" />
</p>

---

## 核心优势

- **纯粹原生与高可靠性**：全 Rust（Edition 2024）驱动，基于 GPU 加速的 GPUI 桌面渲染架构；主 crate 启用 `#![forbid(unsafe_code)]`（`unsafe_code = "forbid"`），所有 Win32 系统集成均被隔离于独立的 [`crates/marktype-win`](crates/marktype-win)。
- **源码保真、即时所见即所得**：在即时渲染（Live Preview）、纯源码（Source）与只读阅读（Reading）三视图间无缝切换；严格保留原始 `CRLF`/`LF` 行尾、YAML Frontmatter 与原始 HTML 片段，不擅自改写用户的 Markdown 文本。
- **技术与学术写作开箱即用**：内置 `syntect` 语法高亮代码块、支持行内单元格编辑与行列调整的交互式 GFM 表格、纯 Rust 2D LaTeX 数学公式排版、纯 Rust `mermaid-rs-renderer` 矢量流程图/时序图/饼图、GitHub Callouts，以及本地图片/Windows 剪贴板截图自动落盘至 `assets/`。
- **出版级双引擎一键导出**：
  - **Typst PDF（`Ctrl+Shift+P`）**：自动同步文档 Frontmatter 元数据，内置 3 套中英双语模板（`tech-doc` 现代技术文档、`formal-spec` 正式规格书、`brief-report` 简洁汇报）及自定义模板目录，支持 Mermaid 矢量嵌图与后台调用 `typst` 编译 PDF。
  - **单文件 HTML5（`Ctrl+Shift+E`）**：内置主题配色 CSS、`syntect` 代码高亮、原生 MathML 公式、内联 Mermaid SVG、可折叠目录与可选 Base64 本地图片打包。
- **本地优先与防丢保护**：原子临时文件写入配合 SHA-256 外部修改冲突检测，异步有序生成恢复日志（防崩溃草稿备份），并支持无网络、无遥测的纯粹本地工作流。

---

## 功能全景与视觉体系

<p align="center">
  <img src="docs/images/publishing-and-themes.svg" alt="MarkType Themes and Publishing Export" width="100%" />
</p>

| 模块 | 核心能力 |
| --- | --- |
| **编辑与视图** | 结构化即时渲染（`prose_engine` / `rich_editor`）、纯源码视图（`Ctrl+Shift+M`）、只读阅读模式（`Ctrl+Shift+R`）、段落聚焦（`F8`）、打字机居中（`F9`）、正则与选区查找替换（`Ctrl+F` / `Ctrl+H`） |
| **工作台与导航** | 多标签页并行编辑（下划线极简标签 + 悬停预览 + 右键上下文操作）、全高度可折叠侧边栏（`已打开` / `本地目录`文件树 / `最近浏览`）、宽屏停靠目录 & 窄屏悬浮目录卡片（`Ctrl+Shift+L`）、全局命令面板（`Ctrl+P`） |
| **主题与个性化** | 6 大浅/深双色主题家族（**素白 Paper**、**暖纸 Warm Paper**、**樱雾 Sakura**、**黛青 Slate**、**松烟 Forest**、**玄石 Graphite**），支持跟随系统切换及自定义 `.toml` 主题、独立正文/界面/代码字体选择与缩放 |
| **Windows 原生集成** | 命名管道单实例文件转发、HKCU `.md`/`.markdown` 文件关联注册、任务栏 JumpList 最近文档、CF_DIB / PNG 剪贴板截图直接粘贴插入 |

---

## 系统架构

项目采用严格的特征隔离分层架构，无界面核心层可通过 `--no-default-features` 独立编译与测试：

```mermaid
flowchart LR
    Core["Headless Core\n--no-default-features\ndocument · markdown · projection\nprose_engine · rich_editor · storage · export"]
    Win["Windows Native Crate\ncrates/marktype-win\nNamed Pipe IPC · HKCU Assoc\nJumpList · DIB/PNG Clipboard"]
    Shell["GPUI Desktop Shell\nsrc/desktop/\nWorkbench · TitleBar & Tabs · Sidebar\n2D Math · Mermaid SVG · Settings & Export"]

    Core --> Shell
    Win --> Shell
```

<details>
<summary>目录结构概览（点击展开）</summary>

```text
MarkType/
├── assets/
│   ├── icons/                 # 应用图标与编辑器 SVG 图标集
│   └── templates/             # 内置 Typst 模板 (tech-doc / formal-spec / brief-report)
├── crates/marktype-win/       # Windows Win32 原生集成隔离 crate
├── docs/
│   ├── ARCHITECTURE.md        # 分层架构说明
│   └── images/                # README 展示插图
├── locales/                   # 简体中文 (zh-CN.yml) 与英文 (en.yml) 本地化词条
├── packaging/windows/         # Inno Setup 安装脚本与 Windows 资源清单
├── scripts/                   # 构建、便携包、安装包与质量门禁脚本
└── src/
    ├── document.rs / editing.rs / projection.rs / markdown.rs
    ├── prose_engine/          # 结构化文本块与选区事务引擎
    ├── rich_editor/           # 表格与扩展节点模型
    ├── export/                # Typst PDF 与单文件 HTML5 导出器
    └── desktop/               # GPUI 工作台、渲染画布、主题、设置与弹窗
```

</details>

---

## 快速开始与构建

### 环境要求

- **Rust 工具链**：[`1.100.1`](rust-toolchain.toml)（Edition `2024`，含 `rustfmt` 与 `clippy`）
- **可选依赖**：安装 [`typst`](https://typst.app/) 并加入 `PATH`（或设置 `MARKTYPE_TYPST_BIN`）即可直接将 `.typ` 编译输出为 PDF（未安装时仍可导出 `.typ` 源码与单文件 HTML5）

### 本地运行与打包

```powershell
# 1. 以隔离沙盒模式启动预览（不触碰用户个人文档、设置与恢复草稿）
cargo run --locked -- --preview

# 2. 一键构建 Release 可执行文件（输出至 dist\marktype.exe）
.\build.bat

# 3. 执行完整门禁验证并生成便携版 ZIP（含 .sha256 校验）
.\build.bat -Check -Portable

# 4. 生成 Windows 安装程序（Inno Setup）
.\scripts\build.ps1 -Installer

# 5. 单独运行本地质量门禁（fmt / clippy -D warnings / headless 核心测试 / 全工作区测试）
.\scripts\check.ps1
```

---

## 常用快捷键

| 功能 | 快捷键 (Windows) | 说明 |
| --- | --- | --- |
| 新建 / 打开 / 保存 | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` | 支持多标签切换与 `Ctrl+Alt+S` 全部保存 |
| 打开文件夹 | `Ctrl+Shift+O` | 挂载本地目录并激活实时文件树筛选 |
| 全局命令面板 | `Ctrl+P` | 快速切文档、跳标题、切视图或触发导出 |
| 侧边栏 / 文档目录 | `Ctrl+\` / `Ctrl+Shift+L` | 折叠工作区侧栏或切换左侧/悬浮目录 |
| 源码 / 阅读模式 | `Ctrl+Shift+M` / `Ctrl+Shift+R` | 在即时渲染、纯源码与只读阅读间切换 |
| 查找与替换 | `Ctrl+F` / `Ctrl+H` | 支持正则表达式与当前选区范围替换 |
| 导出 Typst PDF / HTML | `Ctrl+Shift+P` / `Ctrl+Shift+E` | 打开出版级导出配置面板 |
| 段落聚焦 / 打字机模式 | `F8` / `F9` | 专注当前段落写作与光标居中 |
| 偏好设置 / 快捷键速查 | `Ctrl+,` / `Ctrl+/` | 支持自定义快捷键录制与按 `Esc` 逐层关闭 |

---

## 许可证与致谢

- 本项目基于 **MIT License** 开源，详见 [`Cargo.toml`](Cargo.toml) 与 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
- 更多模块分层与技术细节请参阅 [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)。
