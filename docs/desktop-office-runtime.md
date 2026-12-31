# 桌面 Office 转换组件

FileForge 以一次性 CLI 任务提供本机转换。基础构建保留文档读取、结构转换和已配置的外部路线。0.0.5 宿主 `full` 同时编入 WordCraft 和 DeckCraft，静态 HTML 写入仍按需编译。已有的 MiWork PDF 页图包可继续只启用 `pdf-render-native`。

| Cargo feature | 入口 | 运行依赖 |
| --- | --- | --- |
| `word-render-native` | `render --backend wordcraft-native`，`reformat --backend wordcraft-native` | FileForge 与系统字体 |
| `pptx-render-native` | `render --backend deckcraft-native` | FileForge 与系统字体 |
| `html-word-native` | `reformat --backend html-native` | FileForge。SVG 或 Mermaid 的标签需要合适的本机字体 |
| 基础构建的 Linux 外部路线 | `reformat --backend onlyoffice` | 显式安装的 x2t 运行目录 |

```sh
cargo build --locked --profile release-small -p fileforge-cli --features pdf-render-native
cargo build --locked --profile release-small -p fileforge-cli \
  --features word-render-native,pptx-render-native,html-word-native \
  --target-dir target/office
```

可通过 `fileforge --json capabilities` 判断目标包编译了哪些后端。首次源码构建需要解析锁定的 Git 依赖。预构建包直接调用二进制即可。

## 原生调用

```sh
fileforge --json --root "$INPUT_ROOT" render meeting.docx \
  --backend wordcraft-native --trusted-input --to pdf --output-dir "$OUTPUT_ROOT"
fileforge --json --root "$INPUT_ROOT" render deck.pptx \
  --backend deckcraft-native --trusted-input --to png --pages 1,3-5 \
  --output-dir "$OUTPUT_ROOT" --max-side 1600
fileforge --json --root "$INPUT_ROOT" reformat meeting.html \
  --backend html-native --from html --to docx --trusted-input --output-dir "$OUTPUT_ROOT"
```

- WordCraft 使用文件快照的字节调用 Rust 库。整篇 PDF 和 PNG/JPG 的页序以该排版结果为准。旧 DOC 兼容性取决于 WordCraft 本身。旧 DOC 的 FileConvert 专用版式补写未移植。
- DeckCraft 加载整份包并修复演示模型。PNG/JPG 只把选定的可见页写入中间 PDF，再交给 Hayro。清单延续整篇导出 PDF 的页号。遇到隐藏幻灯片时回执记录实际省略页数，打印页序只包含可见页。PDF 输出为整篇。
- `render --backend deckcraft-native --original-slides` 为 PNG/JPG 启用原始幻灯片编号，将隐藏页计入总数及可选范围。清单 `page_numbering=one_based_original_slide`，适用于宿主根据 PPTX 原页比对产物。省略该选项时使用打印页编号。
- `font_check` 使用同一份导出页选择和 DeckCraft 的字体库。检查非隐藏形状及表格中非空文字的主字体族，遇到东亚或复杂文字也检查对应的显式字体设置。跳过隐藏形状及其子形状、合并覆盖格和演讲者备注。只解析文字样式继承，不另行遍历母版、图表或图片文字。此步骤不安装字体，不判断逐字回退。诊断遍历上限为 5 万个节点、2 MiB 文字、32 层组合和 256 个不同字体族查询。
- HTML 路线复用了 FileConvert 的样式层叠、可编辑列表和表格、原生 Word 公式、SVG 和 Mermaid 转换。接受至多 8 MiB 静态 UTF-8 HTML，图片资源以内嵌数据为范围。外链图可保留替代文字，动态页面需先导出静态 HTML。可为图形标签设置 `FILEFORGE_HTML_FONT` 指向本机字体文件，默认尝试 Windows 微软雅黑或 Linux Noto Sans CJK。成品的复杂格式优先使用 DOCX。
- 所有 Office 路线要求操作者授权 `--trusted-input`。`--expect-sha256` 可绑定输入快照。宿主可在进程外终止卡住的任务。CLI 内部的 Rust 同步计算在各处理阶段前后核对超时。

Rust 路线使用 WordCraft、DeckCraft 0.19.1 及其 Craft Libs 版本，版本和 PDF 补丁见锁文件。HTML 路线使用 PDF Oxide 的 HTML/CSS 模块和 Office Oxide 的 DOCX 写入，公式使用 pulldown-latex，图形使用 mermaid-rs-renderer 和 resvg。课件页图共用 FileForge 已有的 Hayro。 [WordCraft](https://github.com/storytold/wordcraft) · [DeckCraft](https://github.com/storytold/deckcraft)

## 独立安装 ONLYOFFICE x2t

可以将同一版本的 x2t、配套动态库和必要资源作为一个与 FileForge 分离的 Linux 运行目录。例如将 DOC/PPT/XLS 升级组件放在 `/opt/miwork/runtimes/x2t/<version>/`。运行目录布局沿用上游，保留版本记录和许可证。拆分 DOC、XLS 和 PPT 的解析库需要验证动态链接及资源闭包，当前独立组件的交付单元是 x2t 运行目录。 [ONLYOFFICE Core 源码及许可证](https://github.com/ONLYOFFICE/core)

```sh
fileforge --json engine-preflight --x2t-exe "$X2T" --from doc --to docx
fileforge --json --root "$INPUT_ROOT" reformat old.doc \
  --backend onlyoffice --engine-exe "$X2T" --from doc --to docx \
  --trusted-input --output-dir "$OUTPUT_ROOT"
```

同样可运行 `xls → xlsx` 和 `ppt → pptx`。预检也接受管理员配置的 `FILEFORGE_X2T`，只检查可执行文件，实际转换显式传回绝对路径。x2t 不参与版本探测，安装验收应跑三条真实转换并核对生成的 OOXML。程序在私有任务目录内启动，进程及其工作目录随任务回收。此 CLI 使用现有操作系统进程回收机制，生产宿主自行负责外部引擎的隔离。默认 CLI 和 MiWork 现有 worker 可以独立更新。

23 号机的 Linux amd64 验证中，FileConvert 的完整 x2t 目录约 227 MiB。试验目录仅保留 x2t、它在原运行目录中链接的共享库和 ICU 数据，约 166 MiB，gzip 归档约 62 MiB。通过 FileForge CLI 使用该目录转换三份旧 Office 夹具，核对了产物摘要、OOXML 主部件和 ZIP 校验。应用部署仍需具备目标系统上的动态库，按 `LD_LIBRARY_PATH=<运行目录> ldd <x2t绝对路径>` 核对链接。精简结果只验证这三条升级路线，PDF 打印所需字体索引、主题及 SDK 脚本需另行保留。

## 本地验收

Windows x64 使用 Rust 1.96 和 `release-small`，基础 CLI 5.9 MiB，启用现有 PDF 页图的变体 11.9 MiB，启用全部 feature 的变体 79.9 MiB。数字均为未压缩的单个可执行文件。MiWork 可按需要构建对应变体。

复测 5 份实际会议 HTML，按源顺序比对 DOCX 的全部 1,995 个非空段落。另用合成用例核对局部颜色、字体、下划线、列表、公式和图形。两份 DOCX 和两份旧 DOC 成功生成 PDF。

《云栖大会介绍》在同机同构建下，全篇 8 页约 0.93 秒，选第 2、5、8 页约 0.36 秒。对应 PNG 摘要逐张一致。此时间来自单次本地调用。

Windows 通过默认工作区测试、全功能 CLI 单测、能力文档和原生 Office/PDF 专项。23 号机的 Linux 容器复测能力文档、引擎预检、原生 Office、DOCX 合并格、OOXML 和 PDF 页图，共 70 项通过。另有 4 个依赖 Poppler 或 qpdf 的用例按工具配置跳过。

2026-12-01 使用 Rust 1.98.1 在本机 Windows x64 验证 GitLab 所用特性
`native-webp,mcp,pptx-render-native`。以本地实际办公文件运行以下任务，
每次调用前后校验输入 SHA-256，生成文件写入临时目录。

| 任务 | 验收结果 |
| --- | --- |
| 两份 PPTX 按原始编号出图 | 选第 1、3、4 页和第 1、2 页，得到 5 张 PNG，逐张核对页号、像素尺寸、SHA-256 和格式解码 |
| 原生 PDF 选页出图 | 第 1 页得到可解码 JPEG，核对页号、尺寸和 SHA-256 |
| DOCX 和 XLSX 文本读取 | DOCX 返回正文和预期中文术语，XLSX 返回非空的存储单元格文本 |
| 配置的输入字节上限 | PDF 超过 1 KiB 配置上限时返回失败，输出目录没有新增文件 |

相同特性组合的本机发布 CLI 冒烟 7 项及语料回归 41 项通过。上述实际办公任务
直接运行 FileForge，GitLab 构建和分发证据另见 [CI 指南](../.gitlab/ci/README.md)。
