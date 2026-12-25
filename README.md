<div align="center">
  <img src="assets/icons/marktype.svg" width="76" height="76" alt="MarkType" />
  <h1>MarkType</h1>
  <p><strong>用 Markdown 分章写作，在正文里排图，把多篇文稿合成一本 PDF。</strong></p>
  <p>
    <a href="https://github.com/willimt/MarkType/releases/latest/download/MarkType-windows-x64-setup.exe"><strong>下载 Windows x64 安装版</strong></a> ·
    <a href="https://github.com/willimt/MarkType/releases/latest/download/MarkType-windows-x64.zip">便携版 ZIP</a> ·
    <a href="https://github.com/willimt/MarkType/releases/latest">更新记录与校验文件</a> ·
    <a href="docs/WRITING_TOOLS.md">写作工具</a> ·
    <a href="docs/PDF_EXPORT.md">排版指南</a>
  </p>
</div>

![青瓷主题下的河谷观察工作区，展示连接式标签栏、精简侧边栏与「墨韵随笔」封面示意](docs/images/workbench-overview.svg)

MarkType 是一款用 Rust 和 GPUI 构建的 Windows 原生 Markdown 编辑器。打开已有文件夹，沿用原来的目录结构写笔记、整理长文和编写技术文档。文稿保存在本地，图片按需上传。

**[v0.7.4 更新](https://github.com/willimt/MarkType/releases/tag/v0.7.4)**　代码块新增持久化「自动换行」按钮（保留与真实逻辑行对齐的行号）及左上角可搜索语言选择器（支持别名匹配与自定义语言）；右上角「写作工具」重构为带二级子菜单与实时勾选状态的下拉菜单，并新增状态栏开关、YAML Frontmatter 快捷插入与复制操作；实时渲染模式在光标处动态显示淡色 Markdown 语法标记（可一键隐藏）；修复部分合法 GFM/CommonMark 文稿被静默锁死在源码模式的问题，退出源码模式时自动重试解析并提示报错。

**快速开始**　安装版可关联 `.md` 和 `.markdown` 文件。便携版解压后运行 `marktype.exe`。按 `Ctrl+O` 打开文稿，或按 `Ctrl+Shift+O` 打开整个文件夹。

| 想做什么 | 从这里开始 |
| --- | --- |
| 在一整个文件夹里找一句话 | `Ctrl+Shift+F` 搜索正文，选中结果跳到原文。 |
| 从以前的版本找回一段文字 | `Ctrl+Alt+H` 比较本地历史，恢复后可撤销。 |
| 将文内的本地图片批量上传 | `Ctrl+Alt+I` 选择图片，检查链接或更换图床。 |
| 发给同事一份可继续编辑的文稿 | 「写作工具 → 打包 Markdown 与图片」生成 ZIP。 |

## 边写边看排版

在正文里直接编辑，公式和图表就地呈现。空行输入 `/` 打开插入菜单，选中文字调出格式栏。按 `Ctrl+Shift+M` 查看源码，按 `Ctrl+Shift+R` 切换只读模式。

![源码与即时渲染对照示意，展示月均值公式和 Python 代码](docs/images/markdown-comparison.png)

- **从模板起笔**　`Ctrl+Shift+N` 新建技术文档、会议纪要、阅读笔记或周报。用 `Ctrl+Alt+J` 保存常用片段，输入 `;日报` 后按 `Tab` 即可展开同名片段。
- **整理资料**　直接粘贴网页选区或 Excel 表格，按需增删行列、对齐或按当前列排序。支持 LaTeX 公式、Mermaid 图表和多语言代码高亮。
- **专注长文**　按 `F8` 聚焦段落，按 `F9` 让光标居中。点底部字数查看今日净增和分节字数。中英文排版可先看差异，再一键应用。

## 在正文里编辑图片

拖入一张或多张图片，或按 `Ctrl+V` 粘贴截图。**默认保存在本地**，随文稿放入旁边的 `assets/` 目录。未保存的草稿会在首次保存时带上引用的图片。

![图片操作示意，左侧拖动四角调整大小，右侧选择保存到本地或上传到 COS](docs/images/image-workflow.svg)

- **调整大小**　单击图片，拖动任一角等比缩放，鼠标旁会显示宽高。拖动中按 `Esc` 取消，松手后按 `Ctrl+Z` 撤销。工具栏的「小」「中」「原宽」分别对应 280 px、480 px 和自适应。
- **修改属性**　点铅笔图标编辑图片地址、图注、宽度和对齐。双击放大，滚轮缩放，拖动平移，左右方向键切换图片。
- **管理整篇文稿的图片**　按 `Ctrl+Alt+I` 批量上传或下载、迁移图床、裁剪和旋转副本。上传前可限制宽度、压缩或转为 WebP。未引用的图片可先移入[可恢复的归档](docs/WRITING_TOOLS.md#整理图片)。
- **指定宽度**　在源码里写 `![河谷|640](river.jpg)`，图注只显示「河谷」。省略图注可写 `![|640](river.jpg)`。也支持 `640x480`，按宽度等比显示。编辑器和 HTML、Typst 导出都能识别这些写法。

### 选择图片保存位置

按 `Ctrl+,` 打开「设置 → 图片」。点「配置云存储」填写服务信息，再选择保存位置。

| 保存位置 | 拖入图片或粘贴截图时 |
| --- | --- |
| **本地**（默认） | 保存到文稿的资源目录，插入相对路径。 |
| **每次询问** | 每批图片选择一次，适合交替处理私密截图和公开配图。 |
| **远程** | 后台自动上传，成功后插入 HTTPS 链接。 |

未配置云存储时，截图保存在本地。从资源管理器复制的图片文件和通过文件选择器插入的图片始终保存在本地。

上传时可以继续写作。切换文稿或移动光标后，点状态栏的「上传结果」查看缩略图、插入当前文稿或复制 Markdown。部分上传失败时，可只重试失败项，或把失败项改存本地。排队期间文件发生变化时，请重新拖入。

**待插入的截图和链接不会随草稿保存。** 退出或更新前如有待处理图片，点「返回处理」即可继续。放弃队列不会删除已上传的云端文件。

<details>
<summary><strong>配置图片上传 · 腾讯云 COS、阿里云 OSS、R2、MinIO</strong></summary>

填写存储桶、区域和两项访问密钥。Windows 版将密钥保存在凭据管理器中。每张上传图片最大 20 MiB。

| 服务 | 存储桶示例 | 区域示例 | 配置说明 |
| --- | --- | --- | --- |
| [腾讯云 COS](https://cloud.tencent.com/document/practice/436/41284) | `notes-1250000000` | `ap-guangzhou` | 桶名含 APPID，填写 SecretId 和 SecretKey |
| [阿里云 OSS](https://help.aliyun.com/zh/oss/developer-reference/putobject/) | `notes` | `cn-hangzhou` | 填写 AccessKey ID 和 AccessKey Secret |
| [Cloudflare R2](https://developers.cloudflare.com/r2/api/s3/api/) | `notes` | `auto` | 选「兼容 S3」，服务地址填 `https://<ACCOUNT_ID>.r2.cloudflarestorage.com` |
| MinIO | `notes` | `us-east-1` | 选「兼容 S3」，填写实际区域和服务地址，例如 `https://s3.example.com` |

**图片访问地址** 应指向可直接读取图片的 HTTPS 桶根目录，例如 `https://img.example.com` 或 `https://s3.example.com/notes`。COS 和 OSS 留空时使用桶域名。目录前缀单独填写，默认为 `images`。MarkType 不会更改桶权限。使用 R2 时可参考[公开访问配置](https://developers.cloudflare.com/r2/buckets/public-buckets/)。

配置页会显示示例图链。刚上传的图片使用本地缓存预览，分享前请在浏览器的隐私窗口中确认链接可直接访问。要自动加载文稿里的其他外链，请开启「设置 → 图片 → 允许加载远程 HTTPS 图片」。

</details>

## 切换文稿，定位章节

在「数据分析」中按 `Ctrl+P` 打开 Spotlight 命令面板，点顶部「全部」「命令 >」「标题 @」「文件 #」芯片快速筛选范围，输入「月均值」并选中「从读数到月均值」即可跳转。

![Spotlight 命令面板示意，包含作用域芯片、选中「从读数到月均值」及底部快捷键提示](docs/images/heading-navigation.svg)

- **调整章节**　未停靠时悬停极简浮动细条大纲即可快速预览，或按 `Ctrl+Shift+L` 固定大纲。拖动标题可连同子节移动，点正文标题左侧箭头可折叠内容。
- **查找引用**　查看指向当前文稿的链接，支持 `[[笔记]]` 和相对路径。重命名前可预览哪些文稿需要同步修改。点标题栏 `←` / `→` 或按 `Ctrl+Alt+←` / `Ctrl+Alt+→` 前进后退。
- **整理标签**　左右拖动标签调整顺序，靠近两端可自动滚动。右键固定常用文稿，重启后仍固定在左侧。
- **对照阅读**　右键标签，在右侧打开只读参考稿，左右独立滚动。
- **切换文件**　从侧边栏打开新文稿时，MarkType 会在后台读取并整理大纲。连续选择多个文件时，以最后一次选择为准。按 `Ctrl+Shift+T` 可重新打开最近关闭的文件。
- **切换工作区**　按 `Ctrl+Alt+O` 切换工作区。每个工作区记住标签顺序和当前文稿，切换时保留未保存的编辑。

在一篇约 1 MB、含 1,000 个标题和 2,000 段中文正文的测试稿上，文稿解析、大纲和字数统计的总耗时从 **117 毫秒降至 10 毫秒**。测试不含磁盘读取和窗口绘制，复杂排版的耗时会有所不同。[查看测试方法与结果](docs/PERFORMANCE.md)

## 检查与发布

在「写作工具 → 发布前检查」查看标题层级、公式、图片和链接问题，点击结果定位原文。**默认只检查本地内容**。需要验证外部网址时再选择联网检查。

要将多篇文稿合成一本 PDF，选择「合并导出 PDF」，添加文件或文件夹，调整章节顺序，再选模板预览。各章的本地图片按原目录解析，无需手工合并源文件。

| 用途 | 默认快捷键 | 导出效果 |
| --- | --- | --- |
| **排版打印** | `Ctrl+Shift+P` | 选择 PDF 模板，逐页预览，调整页眉、页码和双面装订。支持图表与公式编号、交叉引用。 |
| **离线分享** | `Ctrl+Shift+E` | HTML 内含主题、折叠目录、MathML 公式和 SVG 图表。可嵌入文稿目录中的本地图片，网络图片仍需联网。 |

### 同一篇《山径与城市之间》，六种版式

在文稿中按 `Ctrl+Shift+P`，再按 `Alt+T`，即可离线浏览中英文封面和正文样张。点击样张可放大查看。

![现代技术文档、正式规格书和简洁汇报的首页](docs/images/templates-technical.png)

![墨韵随笔、学术论文和自然手记的首页](docs/images/templates-writing.png)

<details>
<summary>展开对比正文排版 · 中文规格书与英文自然手记</summary>

![正式规格书的中文正文节选，展示分级编号与三线表](docs/images/formal-spec-detail.png)

![自然手记的英文正文节选，展示叶片章标与浅绿色表头](docs/images/field-notes-detail.png)

查看完整页面　[中文规格书](assets/template-samples/formal-spec/zh-body.png) · [英文自然手记](assets/template-samples/field-notes/en-body.png)

</details>

浏览内置样张和导出 `.typ` 源码无需额外安装。**预览自己的文稿、预览自定义模板和生成 PDF 需要 [Typst CLI](https://typst.app/)**。将 `typst.exe` 加入 `PATH`，或用 `MARKTYPE_TYPST_BIN` 指定路径。

要沿用团队版式，可以从内置模板创建副本，在「设置 → 导出」中设为默认。请仅导入可信模板。详见[模板制作、导入与文档级配置](docs/PDF_EXPORT.md)。

## 选择适合阅读的主题

六组配色各有浅色和深色版本，可跟随系统切换。在「设置 → 外观」里可以分别调整界面、正文与代码字体，也可以加载自定义 `.toml` 主题。

![原纸、羊皮纸、樱粉、青瓷、松林和钴蓝的深浅配色](docs/images/theme-pairs.svg)

## 使用与开发

<details>
<summary>常用快捷键</summary>

| 操作 | 默认快捷键 |
| --- | --- |
| 新建 / 打开 / 保存 / 全部保存 | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Alt+S` |
| 打开文件夹 / 切换工作区 | `Ctrl+Shift+O` / `Ctrl+Alt+O` |
| 命令面板 / 侧边栏 / 文档大纲 | `Ctrl+P` / `Ctrl+\` / `Ctrl+Shift+L` |
| 源码 / 只读阅读 | `Ctrl+Shift+M` / `Ctrl+Shift+R` |
| 查找 / 替换 | `Ctrl+F` / `Ctrl+H` |
| 编辑链接 / 打开链接 | `Ctrl+K` / 按住 `Ctrl` 单击 |
| 段落聚焦 / 打字机模式 | `F8` / `F9` |
| 导出 PDF / 打开模板库 | `Ctrl+Shift+P` / 在导出窗口按 `Alt+T` |
| 导出 HTML | `Ctrl+Shift+E` |
| 设置 / 快捷键速查 | `Ctrl+,` / `Ctrl+/` |

</details>

<details>
<summary>文件保存、草稿恢复与版本更新</summary>

- **打开与保存**　从外部打开的文件默认只读，按 `Ctrl+Shift+R` 返回编辑。保存时使用 UTF-8，移除 BOM，默认保留 LF 或 CRLF。即时编辑可能改写所编辑块的标记形式，需要精确保留时请使用源码模式。
- **冲突与恢复**　保存前检查文件是否被其他程序改动，再以原子替换写入。草稿按间隔异步记录，异常退出时最近的修改可能尚未写入。单次恢复会话最多记录 100 篇文档，单篇正文最多 64 MiB，合计最多 512 MiB。
- **更新与降级**　在「设置 → 应用更新」中手动检查更新，下载后会校验 SHA-256。从 v0.3.2 起，超过 64 KiB 的恢复正文单独保存。降级到更早版本前，请先将所有草稿保存为文件。

</details>

<details>
<summary>从源码运行、测试与打包</summary>

项目使用 Rust 1.100.1 和 Edition 2024。主 crate 禁止 `unsafe`，Win32 调用集中在 `marktype-win`。在 Windows 上从仓库根目录运行以下命令。构建安装包还需 Inno Setup 6。

```powershell
# 隔离预览，不加载个人工作区和恢复草稿
cargo run --locked -- --preview

# 格式、Clippy、核心与工作区测试
.\scripts\check.ps1

# 复现无界面编辑基准
cargo run --locked --release --no-default-features --example editor_perf

# 测量首次打开中文长文时的解析、大纲和字数统计耗时
cargo run --locked --release --no-default-features --example editor_perf -- --large-open

# 构建可执行文件，或同时生成便携包和安装包
.\build.bat
.\scripts\build.ps1 -Installer -NoPause
```

</details>

[架构设计](docs/ARCHITECTURE.md) · [性能基准与测量条件](docs/PERFORMANCE.md) · [MIT 许可证](LICENSE) · [第三方声明](THIRD_PARTY_NOTICES.md)
