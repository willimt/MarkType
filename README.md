# MarkType

**MarkType 是一款 Windows Markdown 编辑器。** 打开本地文件夹就能开始写作。在正文里排图、写公式、整理章节。分享时，可导出单页 HTML、打包 Markdown 和图片，或用 Typst 排成 PDF。

[下载安装版](https://github.com/willimt/MarkType/releases/latest/download/MarkType-windows-x64-setup.exe) · [下载便携版](https://github.com/willimt/MarkType/releases/latest/download/MarkType-windows-x64.zip) · [v0.8.0 更新说明](https://github.com/willimt/MarkType/releases/tag/v0.8.0) · [写作工具指南](docs/WRITING_TOOLS.md) · [PDF 排版指南](docs/PDF_EXPORT.md)

## 安装与打开

| Windows x64 | 使用方法 |
| --- | --- |
| 安装版 | 运行 `MarkType-windows-x64-setup.exe`。可选择桌面快捷方式，以及关联 `.md`、`.markdown` 文件。 |
| 便携版 | 解压 `MarkType-windows-x64.zip`，运行其中的 `marktype.exe`。设置和恢复数据仍保存在本机应用数据目录。 |

需要核对下载文件时，在[对应版本的发布页](https://github.com/willimt/MarkType/releases/latest)下载同名 `.sha256` 文件。在下载目录打开 PowerShell，运行 `Get-FileHash .\MarkType-windows-x64.zip -Algorithm SHA256`，对比两处的哈希值。校验安装包时将文件名换成安装版的文件名。

从资源管理器双击打开的文稿默认只读。要改动它，按 `Ctrl+Shift+R` 回到编辑模式。在应用内按 `Ctrl+O` 可直接打开文件，按 `Ctrl+Shift+O` 可打开文件夹。已有文稿可以留在原来的目录中。

## 五分钟写出一篇笔记

1. **动笔。** 按 `Ctrl+N` 新建文档，输入 `# 河边散步`，回车另起一段。也可以先在欢迎稿里试写，再按 `Ctrl+S` 选个保存位置。
2. **排版。** 选中一句话，在格式栏点加粗。空行输入 `/` 插入表格，或把带表头的 Excel 区域粘贴到空段落。输入 `## 清单`，再写几个待办事项。
3. **配图。** 拖入一张图片，选中后拖动四角调整宽度。按 `Ctrl+S` 保存。默认情况下图片就在文稿旁的 `assets/` 文件夹里。
4. **找回一句话。** 按 `Ctrl+P`，输入 `@清单` 跳到该节。用 `Ctrl+F` 查找文内文字。需要搜整个文件夹时用 `Ctrl+Shift+F`。
5. **分享。** 按 `Ctrl+Shift+E` 打开 HTML 导出，勾选内联本地图片，预览后保存。发出前把 HTML 单独放到另一个目录，打开检查图片和链接。

![工作区示意图，左侧为文件夹，中间为正文，右侧为目录](docs/images/workbench-overview.svg)

### 选择写作方式

即时渲染模式下可以直接改正文。光标处的淡色 Markdown 标记只用于提示。点代码块左上角可搜索或自定义语言，点击「自动换行」可查看长行。公式与 Mermaid 图表可就地预览。

- 按 `Ctrl+Shift+M` 在即时渲染与纯源码之间切换。即时编辑可能调整已编辑块的标记写法，需要精确保留写法时用纯源码。
- `F8` 聚焦当前段落，`F9` 让光标保持在窗口中间，`F11` 切换专注模式。按 `Esc` 逐层退出。
- `Ctrl+Shift+N` 从模板开始，`Ctrl+Alt+J` 保存常用片段。比如保存一个名为「日报」的片段，输入 `;日报` 后按 `Tab` 展开。
- 在「设置 → 外观」选择主题和界面字号，在「设置 → 编辑器」调整正文、代码字体与行高。六组内置主题都有浅色和深色版本。

<details>
<summary>查看源码、渲染效果和主题示意图</summary>

![同一段含公式和代码的 Markdown 在源码和即时渲染模式下的示意图](docs/images/markdown-comparison.png)

![六组内置配色的深浅主题示意图](docs/images/theme-pairs.svg)

</details>

## 在长文和文件夹中导航

按 `Ctrl+P` 打开命令面板。直接输入关键词，或用前缀缩小范围。选中结果后按 `Enter` 打开。

| 输入 | 查找范围 |
| --- | --- |
| `@清单` | 当前文稿里与「清单」匹配的标题 |
| `#散步` | 打开的标签和工作区文件 |
| `>图片管理` | 命令与写作工具 |

![命令面板示意图，筛选标题并跳到选中的章节](docs/images/heading-navigation.svg)

- **全文搜索**　`Ctrl+Shift+F` 搜索工作区和本窗口打开的文稿，包含未保存的文字。没打开文件夹时仍能搜打开的文稿。用 `Aa` 区分大小写，用 `.*` 开启正则表达式。
- **边找边写**　把搜索或链接结果停靠到侧栏。空间不足时用浮动面板。切换布局会保留关键词和筛选条件。侧栏最多列出前 80 条匹配，点「打开完整面板」查看更多。
- **理顺章节**　`Ctrl+Shift+L` 打开目录。拖动标题会一起移动子节。点正文标题旁的箭头可暂时折叠内容。
- **整理引用**　写下 `[路线](路线.md)` 或 `[[路线]]`。在命令面板搜索「链接与反向引用」查看来往链接。要给文件改名，先保存相关文稿，再用「重命名并更新引用」核对将要改动的文件。确认后会写入磁盘，无法用 `Ctrl+Z` 撤销。
- **对照两篇文稿**　右键另一个标签，选「在右侧对照」。右栏显示只读副本，可独立滚动或开启「同步滚动」。空间不足时文件侧栏会暂时收起。标签可拖动排序、固定或重新打开。用 `Ctrl+Alt+O` 切换工作区。

## 在正文里编辑图片

默认把拖入和粘贴的图片保存在本地，文中使用相对路径。新草稿首次保存时，编辑器会一并带上仍被引用的图片。把文稿移到别处时，记得带上图片目录。

![图片操作示意图，拖动四角改变尺寸，按需选择本地或云端](docs/images/image-workflow.svg)

单击图片后可拖动四角等比缩放，按 `Esc` 取消，松手后可撤销。点铅笔图标修改地址、图注、宽度和对齐。双击进入大图查看，滚轮缩放，拖动平移，左右方向键切换图片。源码里的 `![石桥|640](assets/bridge.jpg)` 表示宽 640 像素，图注为「石桥」。

`Ctrl+Alt+I` 打开图片管理，可检查链接、批量上传或下载、旋转和裁剪副本、迁移图床。清理未引用的资源时可以先[移入可恢复的归档](docs/WRITING_TOOLS.md#整理图片)。

### 什么时候会联网

「设置 → 图片」里的**保存位置**适用于拖入的图片、粘贴的截图和从资源管理器粘贴的图片文件。通过文件选择器插入的图片保存到本地。

| 保存位置 | 行为 |
| --- | --- |
| 本地（默认） | 保存到文稿的资源目录。 |
| 每次询问 | 每批选择保存到本地或上传。适合交替处理私密截图和公开配图。 |
| 远程 | 使用已配置的云存储后台上传，并插入 HTTPS 链接。 |

云存储尚未配置完成时，粘贴的图片会保存在本地。加载文稿里的远程图片另有开关，默认关闭。开启「允许加载远程 HTTPS 图片」、检查外链或下载网络图片时，会联系相应的服务。

**上传时可以继续写。** 等待中的图片不会在正文里留下临时链接。若已切换文稿、原位置发生变化或上传失败，可点「上传结果」，也可按 `Ctrl+P` 搜索同名命令。可插入当前文稿、复制 Markdown、只重试失败项或改存本地。

待插入的截图和链接不会随草稿保存。退出或更新前请先处理队列。放弃队列不会删除已上传的云端文件。

<details>
<summary>配置腾讯云 COS、阿里云 OSS 或兼容 S3 的存储</summary>

在「设置 → 图片 → 配置云存储」填写存储桶、区域和访问密钥。Windows 版使用凭据管理器保存密钥。上传选项可限制宽度、压缩或转为 WebP，每张上传图片的上限为 20 MiB。

| 服务 | 填写提示 |
| --- | --- |
| 腾讯云 COS | 桶名包含 APPID，区域例如 `ap-guangzhou`。 |
| 阿里云 OSS | 填写桶名和区域，例如 `cn-hangzhou`。 |
| Cloudflare R2 | 选「兼容 S3」，区域填 `auto`，服务地址填 `https://<ACCOUNT_ID>.r2.cloudflarestorage.com`。 |
| MinIO | 选「兼容 S3」，填写实际区域和 HTTPS 服务地址。 |

「图片访问地址」指向可直接读取图片的 HTTPS 桶根目录，目录前缀单独填写。COS 和 OSS 留空时使用桶域名。MarkType 不会修改存储桶权限。刚上传的图片可能来自本地缓存，分享前请用浏览器隐私窗口检查访问地址。

</details>

## 保存、找回草稿与恢复旧版本

| 要做什么 | 如何操作 |
| --- | --- |
| 写回文件 | `Ctrl+S` 保存当前文稿，`Ctrl+Alt+S` 全部保存。默认写入 UTF-8 并保留 LF 或 CRLF，移除 BOM。按需在「设置 → 通用」开启「修改后自动保存」。 |
| 找回未保存的编辑 | 重新启动时检查找回的草稿。看到「待手动保存」时，先核对内容，再按 `Ctrl+S`。保留两份可用 `Ctrl+Shift+S` 另存为。 |
| 查看旧版本 | `Ctrl+Alt+H` 查看本地历史和差异。点「恢复到编辑器」后，该文稿的自动保存暂停。按 `Ctrl+Z` 撤销恢复，或按 `Ctrl+S` 确认写回。其他文稿仍按各自状态自动保存。 |
| 解决外部修改冲突 | 另存为可保留当前编辑。重新加载会放弃本窗口的本地改动，请先核对磁盘版本。 |

「自动记录历史」决定是否保留旧正文，可以在历史窗口单独关闭。每篇最多保留 30 版、合计 64 MiB，不含图片。草稿按间隔备份，意外退出可能丢失最近几次输入。每次恢复会话最多记录 100 篇文稿，单篇正文最多 64 MiB，合计最多 512 MiB。重要资料请另行备份。

## 检查与导出

按 `Ctrl+P` 搜索「发布前检查」，核对标题层级、公式、图片和链接。默认检查本地内容，外部网址需要手动选择联网检查。

### 发一页 HTML

`Ctrl+Shift+E` 导出无需脚本的单页 HTML。宽屏上目录停靠在正文右侧，窄屏可折叠。读者可跳到正文，从脚注回到引用处，或返回顶部。宽表格和代码块各自处理溢出，长代码可单独设置自动换行。预览可选择主题，打印深色文稿时可强制使用浅色。不同窗口的临时预览文件相互独立。

单篇文稿需要离线阅读时，请选择内联本地图片。合并稿导出 HTML 时，会自动嵌入可用的本地图片，单篇的偏好保持不变。预览或复制 HTML 时也会提示缺图等问题。远程图片仍需联网。打印时会展开折叠的正文。

v0.8.0 还修正了邮箱自动链接、链接提示、公式上横线等重音，以及带片段标识的本地 SVG 引用。

### 交付可编辑的原稿

在命令面板搜索「打包 Markdown 与图片」。在窗口里确认打包后的文稿名，再保存 ZIP。解压后打开其中的 `.md` 文件即可继续编辑，可收集的配图在 `assets/` 下。默认跳过远程图片，原稿和原目录保持不变。请留意打包时提示的缺图。

### 排成 PDF

按 `Ctrl+Shift+P` 打开 PDF 导出，再按 `Alt+T` 浏览六套模板。确认封面、目录、页眉和页码，点击「页面预览」检查分页。要合并多篇文稿，搜索「合并导出 PDF」，添加文件或文件夹，调整章节顺序后再选模板。

**生成 PDF、预览自己的文稿或自定义模板需要 [Typst CLI](https://typst.app/)**。可在「设置 → 导出」选择 `typst.exe`，或通过 `PATH`、`MARKTYPE_TYPST_BIN` 指定。浏览内置样张和导出 `.typ` 源码无需安装 Typst。详见 [PDF 排版与模板指南](docs/PDF_EXPORT.md)。

<details>
<summary>查看同一篇文稿的六种封面与两页正文样张</summary>

![现代技术文档、正式规格书和简洁汇报的封面样张](docs/images/templates-technical.png)

![墨韵随笔、学术论文和自然手记的封面样张](docs/images/templates-writing.png)

[![正式规格书的中文正文节选，点击查看整页](docs/images/formal-spec-detail.png)](assets/template-samples/formal-spec/zh-body.png)

[![自然手记的英文正文节选，点击查看整页](docs/images/field-notes-detail.png)](assets/template-samples/field-notes/en-body.png)

</details>

## 常用快捷键

| 操作 | 默认键位 |
| --- | --- |
| 新建 / 打开 / 保存 / 另存为 | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` |
| 打开文件夹 / 切换工作区 | `Ctrl+Shift+O` / `Ctrl+Alt+O` |
| 命令面板 / 写作与文档工具 | `Ctrl+P` / `Ctrl+Alt+T` |
| 侧边栏 / 目录 | `Ctrl+\` / `Ctrl+Shift+L` |
| 查找 / 替换 / 搜索工作区 | `Ctrl+F` / `Ctrl+H` / `Ctrl+Shift+F` |
| 编辑链接 / 跟随链接 | `Ctrl+K` / 按住 `Ctrl` 单击 |
| 返回 / 前进 / 重开标签 | `Ctrl+Alt+←` / `Ctrl+Alt+→` / `Ctrl+Shift+T` |
| 源码 / 只读预览 | `Ctrl+Shift+M` / `Ctrl+Shift+R` |
| 图片管理 / 版本历史 | `Ctrl+Alt+I` / `Ctrl+Alt+H` |
| HTML / PDF | `Ctrl+Shift+E` / `Ctrl+Shift+P` |
| 设置 / 快捷键速查 | `Ctrl+,` / `Ctrl+/` |

部分键位可在「设置 → 快捷键」修改。版本更新位于「设置 → 应用更新」。更新器会校验下载文件的 SHA-256。降级前请先将所有草稿保存为文件。

## 从源码运行和维护

项目使用 Rust 2024、GPUI 和 Windows x64 工具链。按仓库的 `rust-toolchain.toml` 安装 Rust，并准备 Visual Studio C++ 构建工具。安装包还需要 Inno Setup 6。主 crate 禁用 `unsafe`，Win32 集成集中在 `crates/marktype-win`。

在仓库根目录打开 PowerShell。预览模式跳过个人工作区和恢复数据，测试保存或恢复时请另用隔离目录和测试副本。

```powershell
cargo run --locked -- --preview
.\scripts\check.ps1
.\scripts\build.ps1 -Installer -NoPause
```

`check.ps1` 依次检查格式、Clippy、无默认功能的核心测试和全工作区测试。构建产物位于 `dist/`。文档和离线图片增删时，请同步更新便携包和安装包的文件清单。

[架构设计](docs/ARCHITECTURE.md) · [性能测量与复现命令](docs/PERFORMANCE.md) · [MIT 许可证](LICENSE) · [第三方声明](THIRD_PARTY_NOTICES.md)
