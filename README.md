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
    <i>结构化即时渲染 · 原生 2D 数学公式与 Mermaid 矢量图 · 一键导出 Typst PDF &amp; 离线 HTML5 · 应用内在线更新</i>
  </p>
</div>

<p align="center">
  <img src="docs/images/workbench-overview.svg" alt="MarkType Workbench Overview" width="100%" />
</p>

---

## 下载与安装

前往 [**GitHub Releases**](https://github.com/willimt/MarkType/releases/latest) 获取最新 **Windows x64** 正式发行包（附 `.sha256` 校验文件）：

| 分发形态 | 文件名 | 适用场景 |
| --- | --- | --- |
| **安装版** | `MarkType-windows-x64-setup.exe` | Inno Setup 安装向导，可选桌面快捷方式与 `.md` / `.markdown` 双击关联 |
| **便携版** | `MarkType-windows-x64.zip` | 解压即用，包含 `marktype.exe` 与说明文档，不修改系统安装目录 |

- **应用内在线更新**：在 **设置 → 应用更新** 或顶部菜单栏检查更新，支持启动后静默检查（每 12 小时最多一次），遇匿名 GitHub API 限流时自动回退网页重定向通道，下载后执行 **SHA-256 校验**、安装版静默升级或便携版原子替换与失败自动回滚。

---

## 核心特性

- **纯粹原生与内存安全**：全 Rust（Edition `2024`）与 GPU 加速 GPUI 桌面架构；主 crate 强制 `#![forbid(unsafe_code)]`（`unsafe_code = "forbid"`），所有 Win32 系统调用均被隔离于独立 crate [`crates/marktype-win`](crates/marktype-win)。
- **源码保真、三视图无缝切换**：在 **Live Preview（即时渲染）**、**Source（纯源码）** 与 **Reading（只读阅读）** 三种视图间瞬时切换；严格保留原始 `CRLF`/`LF` 行尾、YAML Frontmatter 与原始 HTML 片段，不擅自改写用户的 Markdown 文本。
- **技术与学术写作开箱即用**：
  - 内置 `syntect` 语法高亮代码块、交互式单元格 GFM 表格（支持行列增删与自动均宽）、GitHub Callouts。
  - 纯 Rust 原生 **2D LaTeX 数学公式**排版与 **`mermaid-rs-renderer` 矢量图**（支持流程图、时序图、饼图等，直角连线与主题随切随变）。
  - **交互式链接气泡**：在即时渲染模式下单击链接弹出 `打开 / 复制 / 编辑 / 移除` 浮层，`Ctrl+Click` 或阅读模式下单击直接打开外部网址、本地文档、文件夹或标题锚点；支持本地图片与 Windows 剪贴板截图直接落盘至 `assets/`。
- **出版级双引擎一键导出**：
  - **Typst PDF（`Ctrl+Shift+P`）**：自动同步文档 Frontmatter 元数据，内置 3 套中英双语模板（`tech-doc`、`formal-spec`、`brief-report`）并支持用户自定义 `.typ` 模板与目录结构，支持 Mermaid 矢量嵌图与后台调用 `typst` 编译。
  - **单文件 HTML5（`Ctrl+Shift+E`）**：内嵌主题配色 CSS、`syntect` 代码高亮、原生 MathML 公式、内联 Mermaid SVG、可折叠目录与可选 Base64 本地图片打包。
- **本地优先与防丢保护**：原子临时文件写入配合 SHA-256 外部修改冲突检测，异步有序生成恢复日志（防崩溃草稿备份），全程无遥测、可完全离线工作。

---

## 功能全景与视觉体系

<p align="center">
  <img src="docs/images/publishing-and-themes.svg" alt="MarkType Themes and Publishing Export" width="100%" />
</p>

| 模块 | 核心能力 |
| --- | --- |
| **编辑与视图** | 结构化即时渲染（`prose_engine` / `rich_editor`）、纯源码视图（`Ctrl+Shift+M`）、只读阅读模式（`Ctrl+Shift+R`）、段落聚焦（`F8`）、打字机居中（`F9`）、正则与选区范围查找替换（`Ctrl+F` / `Ctrl+H`） |
| **工作台与导航** | 多标签页并行编辑（极简下划线标签 + 悬停预览 + 右键菜单）、可折叠侧边栏（`已打开` / `本地目录`文件树 / `最近浏览`）、**默认右侧并可自由切换左右侧及拖拽调宽（双击还原）** 的停靠/悬浮文档目录（`Ctrl+Shift+L`）、全局命令面板（`Ctrl+P`） |
| **主题与设置中心** | 6 大浅/深双色主题家族（**原纸 Paper**、**羊皮纸 Parchment**、**樱粉 Sakura**、**青瓷 Celadon**、**松林 Forest**、**钴蓝 Cobalt**），支持跟随系统切换与自定义 `.toml` 主题、独立正文/界面/代码字体与缩放、**7 大独立设置分页**（含独立**应用更新**页） |
| **Windows 原生集成** | 命名管道单实例文件转发、HKCU `.md`/`.markdown` 文件关联注册、任务栏 JumpList 最近文档、CF_DIB / PNG 剪贴板截图直接粘贴插入 |

---

## 性能与发布包体积

MarkType 针对高频编辑路径、源码行索引缓存与 Release LTO 编译选项进行了专项优化，详细基准方法与测量环境见 [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md)：

- **孤立段落/标题连续输入同步 Markdown**：`0.577 ms`（段落）/ `0.532 ms`（ATX 标题），相比优化前（`22.363 ms` / `23.988 ms`）提升约 40 倍。
- **大文档定位与全量替换**：`1.9 MiB` 文档单次编辑定位 `0.067 ms`；`16,000` 处字面量替换 `2.501 ms`。
- **Release 产物精简**：可执行文件 `29.38 MiB`（减少 `33.0%`）、便携版 ZIP `10.87 MiB`（减少 `31.3%`）、安装程序 `9.42 MiB`（减少 `23.4%`）。

```powershell
# 复现无界面核心编辑性能基准测试
cargo run --locked --release --no-default-features --example editor_perf
```

---

## 常用快捷键

| 功能 | 快捷键 (Windows) | 说明 |
| --- | --- | --- |
| 新建 / 打开 / 保存 | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` | 支持多标签切换与 `Ctrl+Alt+S` 全部保存 |
| 打开文件夹 | `Ctrl+Shift+O` | 挂载本地目录并激活实时文件树筛选 |
| 全局命令面板 | `Ctrl+P` | 快速切文档、跳标题、切换视图、移动目录位置或检查更新 |
| 侧边栏 / 文档目录 | `Ctrl+\` / `Ctrl+Shift+L` | 折叠工作区侧栏，或展开/收起右侧/左侧/悬浮目录 |
| 源码 / 阅读模式 | `Ctrl+Shift+M` / `Ctrl+Shift+R` | 在即时渲染、纯源码与只读阅读间切换 |
| 查找与替换 | `Ctrl+F` / `Ctrl+H` | 支持大小写、全词、正则表达式与当前选区范围替换 |
| 链接编辑 / 快速打开 | `Ctrl+K` / `Ctrl+Click` | 编辑链接目标，或直接跳转网址、本地路径与 `#标题` 锚点 |
| 阅读翻页 / 跳转 | `Page Up` / `Page Down` / `Ctrl+Home` / `Ctrl+End` | 在只读正文中翻页或跳到开头、末尾 |
| 导出 Typst PDF / HTML | `Ctrl+Shift+P` / `Ctrl+Shift+E` | 打开出版级导出配置面板 |
| 段落聚焦 / 打字机模式 | `F8` / `F9` | 专注当前段落写作与光标居中 |
| 偏好设置 / 快捷键速查 | `Ctrl+,` / `Ctrl+/` | 支持录制自定义快捷键与按 `Esc` 逐层关闭浮层 |

---

## 使用提示与自定义扩展

- **限定替换范围**：跨行选中文本后按 `Ctrl+H`，确认“选区范围”已高亮，可在选区内逐个或全部替换；若外部编辑使范围失效请重新选取。
- **全部保存与跨目录另存**：退出时若有未命名草稿会逐篇询问保存路径；跨目录另存时自动迁移文档引用的受管图片，并在缺图或同名冲突时安全中止，避免覆盖已有资源。
- **离线 HTML 图片内联**：开启“内联本地图片”后，超过 `8 MiB` 等无法内联的图片会保留外部引用并在导出结果中提示。
- **自定义主题与 Typst 模板**：在 **设置 → 外观 / 导出** 中打开对应的本地目录，放入 `.toml` 配色文件或包含 `{{BODY}}` 占位符的 `.typ` 模板（及 `template.json` 子目录）即可自动识别加载。

---

## 系统架构

项目采用严格的特征隔离分层架构，无界面核心层可通过 `--no-default-features` 独立编译与测试：

```mermaid
flowchart LR
    Core["Headless Core\n--no-default-features\ndocument · markdown · projection\nprose_engine · rich_editor · storage\nsearch · updater · export"]
    Win["Windows Native Crate\ncrates/marktype-win\nNamed Pipe IPC · HKCU Assoc\nJumpList · DIB/PNG Clipboard"]
    Shell["GPUI Desktop Shell\nsrc/desktop/\nWorkbench · Writer & ProseView\n2D Math · Mermaid · Updater · Settings"]

    Core --> Shell
    Win --> Shell
```

<details>
<summary>目录结构概览（点击展开）</summary>

```text
MarkType/
├── assets/
│   ├── icons/                 # 应用图标 (marktype.svg / .ico) 与编辑器 SVG 图标集
│   └── templates/             # 内置 Typst 模板 (tech-doc / formal-spec / brief-report)
├── crates/marktype-win/       # Windows Win32 原生集成隔离 crate
├── docs/
│   ├── ARCHITECTURE.md        # 分层架构说明
│   ├── PERFORMANCE.md         # 编辑性能与发布体积基准说明
│   └── images/                # README 展示插图
├── examples/
│   └── editor_perf.rs         # 无界面核心编辑性能基准程序
├── locales/                   # 简体中文 (zh-CN.yml) 与英文 (en.yml) 本地化词条
├── packaging/windows/         # Inno Setup 安装脚本与 Windows 资源清单 (marktype.rc)
├── scripts/                   # 构建、便携包、安装包、自动更新与质量门禁脚本
├── tests/                     # 出版导出与编辑器回归测试套件
└── src/
    ├── document.rs / editing.rs / projection.rs / markdown.rs / search.rs / updater.rs
    ├── prose_engine/          # 结构化文本块与选区事务引擎
    ├── rich_editor/           # 表格与扩展节点模型
    ├── export/                # Typst PDF、单文件 HTML5 与原始 HTML 处理
    └── desktop/               # GPUI 工作台、writer/prose_view、主题、设置与在线更新器
```

</details>

---

## 本地开发与构建

### 环境要求

- **Rust 工具链**：[`1.100.1`](rust-toolchain.toml)（Edition `2024`，含 `rustfmt` 与 `clippy`）
- **可选依赖**：安装 [`typst`](https://typst.app/) 并加入 `PATH`（或设置 `MARKTYPE_TYPST_BIN`）即可直接编译输出 PDF；制作安装程序需 **Inno Setup 6**（`iscc.exe`）。

### 常用命令

```powershell
# 1. 以隔离沙盒模式启动预览（不触碰用户个人文档、设置与恢复草稿）
cargo run --locked -- --preview

# 2. 运行完整本地质量门禁（fmt / clippy -D warnings / headless 核心测试 / 全工作区测试）
.\scripts\check.ps1

# 3. 一键构建 Release 可执行文件（输出至 dist\marktype.exe）
.\build.bat

# 4. 执行门禁验证并生成便携版 ZIP 与 Windows 安装程序（含 .sha256 校验）
.\scripts\build.ps1 -Check -Installer -NoPause
```

---

## 许可证与致谢

- 本项目基于 **MIT License** 开源，详见 [`Cargo.toml`](Cargo.toml) 与 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
- 更多模块分层与技术细节请参阅 [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) 与 [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md)。
