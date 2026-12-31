# FileForge 能力总览与调用指南

这是当前已实现能力的总入口，面向应用接入与后续维护。范围按 CLI 源码、实际 `capabilities` / `formats`、对应测试核对，更新于 2026-12-31。更细的格式行为见[格式矩阵](format-matrix.md)，MiWork 替换判断见[覆盖对照](miwork-coverage.md)，错误及产物合同见[集成契约](integration-contract.md)。历史实验和路线图不作为当前能力清单。

**PPTX 可以整篇或选页导出 PNG/JPG，也可整篇导出 PDF；旧 PPT 也可以通过 LibreOffice 导出。入口是 `render`。** `convert --to png` 不受支持，不代表 FileForge 不能导图；`extract-image` 则导出文档内原有的图片，不能替代整页导图。

## 先按任务选择命令

| 需求 | 入口 | 当前输出及条件 |
| --- | --- | --- |
| 文件探测、原件哈希 | `inspect` | 类型证据；`--sha256` 可选完整输入哈希，探测成功不表示全文可读 |
| 多文件探测 | `batch` | 显式文件列表、有限并发、保持输入顺序；不是批量读取/转换 |
| 查询 PDF 页数与按需抽样 | `document-info` | 验证页树后返回总页数。默认不解码页面内容，可抽样最多八页或通过 `--sha256` 取得源版本 |
| 自动读取文档正文 | `document` | 存储文本、来源、节/页与 OCR 信号。`--no-sections` 只保留合并正文，PDF 可用 `--json --sections-only` 只保留逐页正文 |
| 核对来源后读取 DOCX 正文 | `document --docx-body` | 显式 JSON 路线返回源 SHA-256。可用 `--expect-sha256` 在解析 ZIP 前核对原件。可选 `--revision-view accepted` 或 `--revision-view rejected` 只读投影段内简单插入和删除。默认关闭，发现字段为 `capabilities.document.docx_body.revision_view`。[DOCX 正文契约](docx-extraction.md#校验来源后读取正文) |
| Word 标题与区块阅读 | `document-outline` / `document-blocks` | DOCX 逻辑标题及一基正文区块。续读可校验原件 SHA-256 |
| 微信桌面聊天导出 ZIP | `wechat-export` | 显式读取命名文本条目，保留会话边界、消息与源 SHA-256。见[聊天导出合同](wechat-export.md) |
| 工作簿或演示目录 | `office-inventory` | XLSX 工作表名称、顺序、可见性（`--include-defined-names` 可读取定义名称），或 PPTX 幻灯片顺序、隐藏状态 |
| 演讲者备注 | `pptx-notes` | Transitional PPTX 中已存储的演讲者正文段落，可选源幻灯片，独立 JSON 报告。兼容模式跳过未引用的备注部件并记录损失 |
| 合读演示正文和备注 | `document --include-speaker-notes` | PPTX 专用 JSON 模式，可用 `--slides 1,3-5` 限定输出、`--expect-sha256` 核对版本。回执含总页数、原页、正文及备注部件、源 SHA-256。详见[备注合同](pptx-extraction.md#演讲者备注) |
| 旧 Excel 日期 | `xls-dates` | BIFF8 内置日期格式的单元格位置、原始序列号和 ISO 表示 |
| 批量读取正文 | `batch-document` | 最多 32 个显式输入、有界并发、逐项回执 |
| PDF 分页 Markdown / 带框线表格 | `extract --format pdf --to md` / `--pdf-tables` | 前者带源页号，后者返回行列、跨行跨列与单元格文本，并可识别有明确填色边界的单行表；默认不跑表格分析 |
| PDF 框线表格导 Excel | `pdf-tables-xlsx` | 每表一张表，保留合并区域和原始页号，单元格为文本 |
| 显式格式结构解析 | `extract` | CSV/TSV 行列、XLSX 稀疏单元格、DOCX 正文块、PPTX 幻灯片、PDF 页级文本等 |
| UTF-8 局部读取、字面量定位 | `read-text` / `search-text` | 字节窗口或匹配偏移、续读信息；直接面向普通文本文件，不搜索 Office 压缩包正文 |
| 已存储内容转换 | `convert` | 下表 19 个源/目标组合，不启动 Office 或浏览器引擎 |
| 文档页图、Office PDF | `render` | 明确配置的本地引擎；整篇或选页 PNG/JPG，Office 整篇 PDF |
| 批量 PDF 选页图 | `batch-render` | 最多 8 个 PDF，共用显式页范围，最多 2 个并行任务。默认 Poppler，`pdf-render-native` 构建可选 `--backend hayro` |
| 可编辑 PPTX 选页 | `pptx-slice` | 按原幻灯片顺序发布新的 PPTX，保留所选页的版式部件，返回原页到产物的映射 |
| 选页 PDF 产物 | `pdf-slice` | 用显式配置的 qpdf 和 `pdfinfo` 输出选页 PDF 及源页映射 |
| 本机引擎预检 | `engine-preflight` | 返回路线、所需引擎、发现路径和可用状态，可显式探测可执行文件版本 |
| 可编辑文档格式转换 | `reformat` | LibreOffice/Pandoc，以及可选 Rust Word、静态 HTML 和 Linux x2t |
| 文档内原图导出 | `extract-image` | 一次导出选中的原始 PNG/有限 baseline JPEG；DOCX 仅正文 inline 子集 |
| 已有图片处理 | `image` | 可选 feature：PNG 操作及 PNG/JPEG/WebP 转码、缩放、裁剪、旋转/翻转等 |
| 位图像素差、主色与测量裁剪 | `image pixel-diff` / `image dominant-colors` / `image measure-crop` | 可选 `image-processing`。PNG/JPEG/WebP/BMP/GIF 首帧有界像素测量，返回输入摘要，可发布 PNG 热图或裁剪。见[图像测量合同](image-measurement.md) |
| 确定性转换产物核对 | `verify` | 重新生成受支持的 `convert` 结果并逐字节比较已有产物；不比较任意等价文档 |
| 转换前校验 | `plan` | 显式 text/CSV/TSV 的 10 条受限路线；不产生内容或文件，不规划所有其他命令 |
| 能力与格式发现 | `capabilities` / `formats` | 当前构建的能力、路由、feature、限制；不是已安装外部引擎的探测 |
| 读取发行声明 | `fileforge --licenses` | 仅带嵌入声明的宿主发行包，单独调用，标准输出为原始声明文本。用 `--help` 确认入口 |
| MCP 接入 | `serve mcp` | 可选 `mcp` feature，十个只读工具，不能替代完整 CLI |

## 原生读取与结构解析

默认构建即可使用，不需要 LibreOffice、Poppler 或 Pandoc。支持的是各格式的有界子集；一次成功读取也不表示版式、隐藏状态、图片文字或所有辅助内容完整还原。

| 输入 | `document` / `extract` 的实际范围 | 特别选项与限制 |
| --- | --- | --- |
| UTF-8 文本、Markdown 等文本文件 | 全文存储文本；Markdown 不解析成语法树 | 显式 `extract --format text`；不自动猜编码 |
| CSV / TSV | 字符串行列，不猜表头、数值或公式类型 | `extract --format csv\|tsv`；UTF-8、UTF-16LE/BE、GBK、GB18030；分隔符 comma/semicolon/tab/pipe。`document` 只作为普通文本读取，不自动拆表 |
| DOCX | 正文段落/简单表格、文字、有限 Markdown、编号与链接等声明 | `--include-headers-footers` 返回独立页眉页脚故事；`--include-pictures` 返回 inline 图片引用；`--include-merged-cells` 读取受限合并几何。这些模式有冲突约束，见 help，不应随意组合 |
| XLSX | 稀疏单元格、已有值/公式缓存、共享/数组公式元数据、合并与有限数字格式声明 | 精确 `--sheet` / `--sheet-index`、`--range`；不复算公式、不生成显示格式；`extract --format xlsx --name` 可选本地静态定义名称并返回来源 SHA-256。`--max-cells` 与 `--cell-offset` 控制分页，`--cell-pages` 一次验证整本工作簿后返回多页，可用 `--expect-sha256` 核对版本 |
| PPTX | 幻灯片本地文本、简单表格、图片引用、缓存字段与链接等 | `--slides 1,3-5` 保留源序；可能含隐藏页；不继承母版文字、不进行视觉排版；独立 `pptx-notes` 读取支持的备注段落 |
| PDF | 文本层、原始页码、页数、`pdf_type`、待 OCR 页 | JSON 下可用 `--pages 1,3-5`；`--allow-partial-pdf-pages` 保留可读页并返回部分状态/退出码 5；可选 `--pdf-tables` 恢复闭合规则网格；没有 OCR 或通用版面识别 |
| DOC / XLS / PPT | 旧 OLE2 的主正文、BIFF8 单元格、幻灯片文本 | 不保证辅助故事、完整样式和备注；XLS 日期仍可能是序列号，公式不计算 |
| ODT / ODS / ODP | `content.xml` 中的存储正文/单元格/幻灯片文字 | ODS 可回退到类型值；不重建排版或计算公式 |
| RTF | 正文及常见 CJK 代码页 | 不重建版面、完整表格或嵌入对象 |
| EPUB | 按 OPF spine 顺序读取正文 | 不做阅读器排版、图片提取或 DRM 解密 |

DOCX 可显式 `extract --to text|md`，PPTX 可显式 `extract --to text`，PDF 可显式 `extract --to text|md`；其余表示选项以对应命令 help 为准。`document --to text` 为统一纯文本入口，`document --to md` 不支持。

## 原生内容转换路线

<!-- capability-table: convert -->
| 输入 | 目标 |
| --- | --- |
| text | html, md |
| csv, tsv | csv, tsv, html, md, xlsx |
| xlsx | csv, tsv, html, md |
| docx | html |
| pptx | html, md |

上表精确列出 `convert` 的 19 个源/目标组合，`verify` 覆盖相同组合。契约测试会将此表与实际能力报告对照，不能把两个格式枚举当成可任意交叉组合。

- CSV/TSV → XLSX 是生成单个 `Sheet1` 的显式文本单元格工作簿，必须指定输出文件，不生成公式或猜类型。
- XLSX → CSV/TSV/HTML/MD 默认必须明确选择单表；`--all-sheets` 仅适用于 HTML/MD，包括隐藏、veryHidden 和空表。可附 `--range`，公式只读已有缓存，缺缓存会拒绝。
- DOCX/PPTX → HTML/MD 表示已存储内容；图片只可能出现固定缺失占位，不能当成 Office 外观预览。DOCX → Markdown 通过 `extract --to md` 或外部 `reformat`，不是 `convert --to md`。
- DOCX → HTML 可显式启用 `--include-merged-cells`，将受支持的源表格跨度写成 `rowspan`/`colspan`。逐字节 `verify` 使用相同选项。[合并单元格 HTML 合同](docx-extraction.md#html-显式合并单元格子集)
- `verify` 比较精确再生成字节；不核对 `render` / `reformat` 的视觉结果，不验证内容真实性。
- `plan` 仅对 text → HTML/MD、CSV/TSV → CSV/TSV/HTML/MD 校验，默认拒绝公式式文本，无 preserve 选项。

[纯文本](plain-text.md) · [表格重编码](delimited-conversion.md) · [CSV/TSV → XLSX](delimited-xlsx.md) · [XLSX 转换](xlsx-table-conversion.md)

## 文档渲染：整篇和选页

<!-- capability-table: render -->
| 后端 | 输入 | 目标 | 运行依赖 |
| --- | --- | --- | --- |
| wordcraft | doc, docx | png, jpg, pdf | WordCraft；另需 Poppler |
| deckcraft | pptx | png, jpg, pdf | DeckCraft；另需 Poppler |
| libreoffice | doc, docx, ppt, pptx, xls, xlsx, odt, ods, odp, rtf | png, jpg, pdf | LibreOffice；默认用 Poppler，页图可选 Hayro |
| poppler | pdf | png, jpg | Poppler |

`render` 在默认构建中已有上表的外部路线。`capabilities.rendering.available=true` 表示构建有接口，外部引擎需另外配置。外部路线默认调用 `pdfinfo` 检查 PDF，PNG/JPG 另调用 `pdftoppm`，所以 Office → PDF 也需配置 Poppler 目录。启用 `pdf-render-native` 后，LibreOffice 的 PNG/JPG 可传 `--rasterizer hayro`，使用同一任务的排版 PDF 直接出图，只需配置 LibreOffice。调用方显式选择后端。

启用 `pdf-render-native` 的构建增加 PDF → PNG/JPG 的进程内 `render --backend hayro`，由 `capabilities.rendering.native_pdf.available` 发现。该路线读取原 PDF，可限定原页并绑定源 SHA-256，运行时只需 FileForge。单份 PDF 默认按物理尺寸缩放。需要与基于页框坐标的 OCR 对齐时可选 `--pdf-box-units`，用 `--max-source-pages` 进一步限定整份源文件的页数。批量入口 `batch-render --backend hayro` 由 `capabilities.batch_render.native_pdf.available` 发现。 [原生 PDF 页图契约](integration-contract.md#原生-pdf-页图)

以下 Rust Office 排版路线由 `capabilities.rendering.native_office` 列出，按需编译。PNG/JPG 共用进程内 Hayro。

<!-- capability-table: native-office -->
| 后端 | 输入 | 目标 | Cargo feature |
| --- | --- | --- | --- |
| wordcraft-native | doc, docx | png, jpg, pdf | word-render-native |
| deckcraft-native | pptx | png, jpg, pdf | pptx-render-native |

0.0.5 宿主候选的 `full` 配置同时启用上述两条路线。独立 CLI、MCP 和已安装的旧程序需核对 `native_office` 中相应后端的 `available` 和源、目标格式。DOCX 整篇 PDF 使用 `render --backend wordcraft-native --trusted-input --to pdf`。请先确认输入可信，版式仍需对照原件验收。

DeckCraft 页图仅排版选中的可见页，页码与整篇打印 PDF 一致。选择版本、环境和运行时分发见 [桌面 Office 转换组件](desktop-office-runtime.md)。

原生 DeckCraft 加 `--original-slides` 后，PNG/JPG 改用 PPTX 原始页码并可渲染隐藏页。该后端在成功回执和清单的 `font_check` 中列出所选页文字及表格中未找到的字体族。根据 `truncated` 判断检查是否受限，版式仍需检查页图。

运行 `fileforge --json engine-preflight --from pptx --to png` 检查本机候选路线。默认只查询文件系统，按显式路径、配置环境变量、绝对 PATH 目录及平台标准安装位置发现。`--probe-versions` 会执行所找到的引擎，请使用可信路径。`supported` 表示构建支持，`dependencies_ready` 表示本次预检找到所需依赖。实际文档准入和执行由对应命令检查。Demo 复用预检结果。

```sh
# INPUT_ROOT、OUTPUT_ROOT 和工具路径请替换为本机已有的绝对路径；输出父目录需已存在。
# 一次导出整份 PPTX；--pages all 可以省略，默认就是全部页面。
fileforge --root /absolute/input --json render deck.pptx \
  --backend libreoffice --office-exe /absolute/tools/soffice \
  --poppler-bin /absolute/poppler/bin --trusted-input \
  --output-dir /absolute/output --to png --pages all --max-side 1600

# 旧 PPT 同样使用 LibreOffice，选页例子：
fileforge --root /absolute/input --json render deck.ppt \
  --backend libreoffice --office-exe /absolute/tools/soffice \
  --poppler-bin /absolute/poppler/bin --trusted-input \
  --output-dir /absolute/output --to jpg --pages 1,3-5 --max-side 1600

# 已有 PDF 不需要 Office 引擎。
fileforge --root /absolute/input --json render book.pdf \
  --backend poppler --poppler-bin /absolute/poppler/bin --trusted-input \
  --output-dir /absolute/output --to png
```

PNG/JPG 页码是导出 PDF 的 1 基页码，按源页序返回，单次任务可含多页产物；PDF 目标只导出整篇，不支持 `--pages`。XLSX 的 LibreOffice 路线支持 `--sheet '精确名称' --range B2:D8` 打印可见表/区域，区域必须带表名。Excel 仍按打印设置分页，不能将“页”等同于“工作表”。

生成整表预览时，XLS、XLSX、ODS 可显式使用 LibreOffice 的 `--whole-sheet`。Calc 为每张表输出一页，包括隐藏表，并忽略原纸张和打印区域。该模式与 `--sheet`、`--range` 互斥。能力字段为 `rendering.spreadsheet_whole_sheet`。

长 PDF 支持在最多 5000 个源页中选择不超过 256 页出图。整篇渲染仍受 256 页限制。已有 PDF 如需交付选页 PDF，改用 `pdf-slice`，按 `page_map` 查源页与产物页的对应关系。 [渲染及裁页合同](integration-contract.md)

页图默认最长边 1600 像素，JPEG 质量 90，单份输入累计上限 2.56 亿像素和 128 MiB。独立调用方可通过 `--max-side`、`--jpeg-quality`、`--max-total-pixels`、`--max-output-bytes` 调整，`batch-render` 将设置逐份应用。实际参数、像素和字节总量随成功清单返回。不同栅格器的缩放和视觉效果需要实测。

每次任务生成独立目录及 `manifest.json`，回执含 `page_count`、`pages_selected`、`outputs[].source_page/path/width/height/sha256/size_bytes`。原生 CLI 不自动 ZIP 打包；Demo 的整包下载属于界面适配。

字体、隐藏页及复杂图形取决于引擎。DeckCraft 可能跳过隐藏页；LibreOffice Impress 请求包含隐藏页。macOS LibreOffice 未指定 `FONTCONFIG_FILE` 时使用本机字体配置，并复用系统用户缓存目录中的私有字体索引，缓存不可用时使用任务内缓存。演示渲染的默认配置为微软雅黑增加 Hiragino Sans GB、PingFang SC 两个回退字体。Poppler 在多核 macOS 上可以把至少四页的连续 PNG 批次分给两个进程。外部进程需要 `--trusted-input`，并不获得 OS 沙箱、断网或与原 Office 逐像素一致的保证。详见[渲染合同](integration-contract.md#二页图与-pdf-渲染)。

## 可编辑文档转换

<!-- capability-table: reformat -->
| 后端 | 输入 | 目标 |
| --- | --- | --- |
| libreoffice | doc, rtf | docx |
| libreoffice | xls | xlsx |
| libreoffice | ppt | pptx |
| pandoc | docx | md, txt, html |
| pandoc | md | docx, html |
| pandoc | txt | docx, html |
| pandoc | html | docx, md, txt |
| pandoc | pdf | docx |

上表共 15 条路线，使用 `reformat --backend … --engine-exe … --from … --to … --trusted-input --output-dir …`，不支持表外组合或自动回退。LibreOffice 路线不要求 Poppler；Pandoc 路线不要求 LibreOffice。PDF → DOCX 只桥接可完整解码的存储文本，不恢复原版式、表格或图片，遇到扫描页、未知字形或无法写入 Word XML 的文本会拒绝。

FileForge 内置路线及可选后端由 `capabilities.reformat.optional_routes` 发现。每项的 `available` 表示当前构建和平台支持。

<!-- capability-table: optional-reformat -->
| 后端 | 输入 | 目标 | 启用条件 |
| --- | --- | --- | --- |
| wordcraft-native | doc | docx | word-render-native |
| wordcraft-native | docx | doc, html | word-render-native |
| html-native | html | docx, doc | html-word-native |
| native | md | docx, html, json | FileForge 默认 |
| native | txt | docx, html | FileForge 默认 |
| native | html, rtf | docx, md, txt | FileForge 默认 |
| native | rtf, docx | html | FileForge 默认 |
| native | docx | md, txt | FileForge 默认 |
| native | pdf | docx | FileForge 默认，已存文字层 |
| onlyoffice | doc | docx | Linux，显式 x2t 路径 |
| onlyoffice | xls | xlsx | Linux，显式 x2t 路径 |
| onlyoffice | ppt | pptx | Linux，显式 x2t 路径 |

`reformat --expect-sha256` 可在转换前核验源快照。Rust 路线只需 FileForge。x2t 由独立目录提供，是否找到由 `engine-preflight` 单独报告。 [桌面 Office 转换组件](desktop-office-runtime.md)

直接使用 `reformat` 即可启用 FileForge 的内置文档转换。默认输出独立 HTML，TXT 以字面文本处理。MiWork 选用 `--profile miwork-pandoc` 可生成 HTML 片段并保留历史 TXT 表示。MD → JSON 发布 Pandoc 文档结构，供下游使用自有样式。图片读取限于主文档目录内的受准入相对资源。真实结构或资源损失写入回执。 [原生转换合同](integration-contract.md#原生文档转换)

PPTX → 可编辑选页是独立命令 `pptx-slice`，可用 `--slides 1,3-5 --output-dir /absolute/output`。它保留所选页及关联的主题、布局、备注和已引用媒体，返回 `slide_map` 并报告省略项。

[可编辑格式合同](integration-contract.md#office-格式转换) · [PPTX 选页合同](integration-contract.md#可编辑-pptx-选页)

## 图片相关的三种能力

| 任务 | 入口 | 边界 |
| --- | --- | --- |
| 将整页文档变成图片 | `render` | 上述外部引擎路线，一次可以导出全部页面 |
| 获取 DOCX/PPTX 内已存在的图片 | `extract-image --format docx\|pptx --picture N` | 导出一个原始图片部件，只有结构检查，不应用裁剪/旋转/遮挡；DOCX 仅正文 inline 子集，浮动 anchor 不支持 |
| 处理已经存在的位图 | `image` | 需 `image-processing`；不接受 PPTX、PDF 等文档作为输入 |
| 比较、测色、裁剪归一化位图 | `image pixel-diff` / `image dominant-colors` / `image measure-crop` | 需 `image-processing`。默认同尺寸比较，显式对齐或 MiWork 比较配置可缩放重建图。BMP/GIF 仅准入三个测量命令，GIF 回执标明仅使用首帧。测量裁剪可按指定倍数发布详情 PNG |

`image` 提供 PNG 的 info/reencode/optimize/rotate/crop/resize；PNG/JPEG/WebP 的 info/transcode 可做受限互转，同格式转码也支持。transcode 可组合 EXIF 朝向、裁剪、四分之一旋转、翻转及缩放，透明转 JPEG 必须明确背景；不默认放大。PNG optimize 为保持样本/元数据的无损优化且不会变大，JPEG 再编码有损。WebP 默认纯 Rust 无损编码，原生有损/无损模式需 `native-webp`。

JPEG 与原生有损 WebP 可使用 `--target-bytes` 做有限质量采样，无法达到目标时不发布超额产物；不是全局最优质量搜索，也不能与缩放/几何或 `--png-common` 组合。格式、metadata、色彩、像素数均有子集限制，不支持 GIF 动画、SVG 或任意图片格式。详见[图片调用指南](../skills/fileforge/references/images.md)。

## 构建、库与 MCP 范围

| 构建 | 新增能力 | 不应误读为 |
| --- | --- | --- |
| 默认 `cargo build --locked -p fileforge-cli` | 读取、结构、转换、核对、渲染/重排接口、原图导出、文本窗口/搜索 | 渲染引擎已安装 |
| `--features image-processing` | PNG/JPEG/WebP 图片处理及 BMP/GIF 首帧像素测量 | 文档页图必须开启此 feature |
| `--features native-webp` | 隐含 image-processing，增加 libwebp 原生编码 | 全格式任意互转或硬资源隔离 |
| `--features mcp` | `serve mcp` 十个只读工具 | CLI 所有命令均已暴露到 MCP |

`fileforge-core` 提供 Rust 的 Policy、存储内容读取/转换/核对、原图导出及可选图片模块。`render` / `reformat` 的外部进程编排在 CLI；当前没有等价公开 core 渲染库接口。Demo 是独立的 Streamlit 适配界面，不能用其已接入按钮来判断本体能力。

MCP 工具为 `fileforge_capabilities`、`fileforge_inspect`、`fileforge_plan`、`fileforge_extract`、`fileforge_document`、`fileforge_document_info`、`fileforge_read_text`、`fileforge_search_text`、`fileforge_convert`、`fileforge_verify`。MCP convert/plan/verify 暴露 text/CSV/TSV 的 10 条路线，extract 支持 text/CSV/TSV/XLSX/DOCX/PPTX 子集（Office 需显式存储内容确认）。`fileforge_document_info` 查询 PDF 页数和可选样本状态，`fileforge_document` 用 `accept_stored_content:true` 读取正文，可显式允许 PDF 部分页结果。引擎预检、渲染、reformat 和文件产物通过 CLI 使用。 [完整 MCP 合同](mcp-stdio.md)

## 使用前必须读取的结果与限制

1. 运行当前二进制的 `capabilities` 和相关 `--help`；`workflow_routing` 指出任务入口。`formats.conversion_output` 只属于 `convert`，不能用它否定 `render` / `reformat` / `image`。
2. 区分“接口存在”“依赖已配置”“当前文件通过准入”“结果视觉通过”。能力报告不代替实际输入测试；构建或历史 CI 成功不代替当前平台引擎验收。
3. 解析 `exit_code`、`status`、`fidelity`、`notices`、`warnings`、`losses`、`diagnostics`；CLI 默认 OOXML lossy，库 Policy 默认 strict。DOCX 兼容模式可省略节内的页码编排设置并记录损失，通过 `ooxml_compatibility.lossy.docx_omits_section_page_numbering` 发现。兼容省略不是无损读取，选择页/格也不是隐私边界。
4. 单文件发布不覆盖已有文件；Windows/macOS 可能已发布但 exit 1，须按 `publication` 与实际哈希对账。文档渲染则核对任务清单和每个产物。[原子发布](atomic-output.md)
5. OCR、解密、PDF 版式恢复、公式复算、浏览器截图/HTML CSS 排版、Office 任意编辑、知识索引与在线鉴权不由 FileForge 提供。ZIP/GZIP 只有有限探测，没有通用解包；不支持音视频处理。见[已知限制](known-gaps.md)。

当前 Mac 的真实文件、整篇 PPT、字体和进程清理证据见[质量复测](quality-validation-20261110.md)。其他平台、不同字体和引擎版本需独立验证。

## 实现入口

| 关注点 | 实现位置 |
| --- | --- |
| CLI 参数、命令分发、机器能力报告 | [main.rs](../crates/fileforge-cli/src/main.rs) |
| 文档页图/PDF 后端及进程收尾 | [render.rs](../crates/fileforge-cli/src/render.rs) |
| 可编辑文档转换白名单 | [reformat.rs](../crates/fileforge-cli/src/reformat.rs) |
| 已有图片命令与 feature 选项 | [image_cli.rs](../crates/fileforge-cli/src/image_cli.rs) |
| Rust Policy 与核心模块导出 | [core/lib.rs](../crates/fileforge-core/src/lib.rs) |
| Rust 统一正文接口 `document::extract` / `extract_with_options` | [core/document.rs](../crates/fileforge-core/src/document.rs) |
| MCP 工具 schema、能力报告与请求分发 | [mcp/lib.rs](../crates/fileforge-mcp/src/lib.rs) |
| 文档与机器路线自动对照 | [capability_docs.rs](../crates/fileforge-cli/tests/capability_docs.rs) |

## 文档维护与复核

主入口：[README](../README.md) → 本页 → [格式矩阵](format-matrix.md) / [集成契约](integration-contract.md)。技能入口：[FileForge Skill](../skills/fileforge/SKILL.md)。实验、ADR 和路线图中的历史结论必须带上下文，不可覆盖本页当前状态。

修改命令或路线时，同步源码能力报告、本页矩阵、格式/集成文档及对应测试。`crates/fileforge-cli/tests/capability_docs.rs` 将本页 convert/render/reformat 矩阵与当前二进制报告对照，并以真实 ODF/EPUB/RTF/OLE2 探测检查格式声明；文档链接另由 `python3 scripts/check_docs.py` 检查。默认与全功能构建均需检查，不能拿 feature 不可用误报为整个项目不支持。
