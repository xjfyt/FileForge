# FileForge 对 MiWork 文件处理能力的覆盖

FileForge 当前完整能力以[能力总览](capabilities.md)及当前构建的 `capabilities` 为准。下文 MiWork 行为固定于所列源码基线；不能用其历史测试段落判断 FileForge 当前是否支持某功能。PPT/PPTX 整篇/选页导图、XLSX 可见表/A1 区域打印均已实现。

审计日期 2026-11-10。MiWork 对照基线为本地相邻仓库提交 `9d1238acff1e7265552b7992cedf3bf47d708c01`，依据已注册工具、执行路由、格式读取器和宿主接线。云端部分记录客户端实现的请求与回执契约，本轮没有调用生产服务或上传样本。

2026-11-13 的本地接入以 MiWork `c2001c8c` 为基线增加了可选 FileForge worker。设置 `MIWORK_FILEFORGE_EXE` 后，`pdf_read(mode=info)` 查询验证页数、源 SHA-256 和可选样本。`pdf_read(mode=text,pages="1,3-5")` 返回待 OCR 页、失败页与逐页正文，可传 `expectedSha256` 验证源版本。旧正文和 probe 入口沿用原实现。按回执页号使用 `file_convert(engine=local,indexes)` 出图时，也可传同一摘要再调用图片 OCR。框线表可由 FileForge `pdf-tables-xlsx` 生成工作簿。 [接入与验收计划](proposals/agent-document-processing.md)

表中的「可承接」指同一类本地操作可用 FileForge 实现，仍需适配宿主的参数与回执。「部分」指仅覆盖明确列出的格式、输出或语义。「宿主」指产品权限、第三方服务或业务状态仍由 MiWork 负责。

## 转换、渲染与写入

| MiWork 入口或路线 | 实际实现 | FileForge 覆盖与接入边界 | MiWork 证据 |
| --- | --- | --- | --- |
| `file_convert` Office → PDF | Word、演示和 Excel 家族优先 Office 自动化，其次探测到的 LibreOffice；可按市场走云 `toPdf`。Windows 隐藏独立 Microsoft Office 实例；macOS PDF 导出另有 AppleScript 路线 | **可承接显式本地导出**。LibreOffice 后端支持 DOC/DOCX/PPT/PPTX/XLS/XLSX/RTF/ODF 家族，另可选择 WordCraft 或 DeckCraft 的指定格式。Microsoft Office 实例管理和云回退由宿主处理，引擎、字体、分页和版式须独立验收 | M1、M2 |
| `file_convert` Office → 页图 | Windows 隐藏 Office 导 PDF 后用 Hayro；可按市场走云 `toImg`。WPS 安装探测不代表可隔离的 Microsoft Office 实例。非 Windows 没有相同的本机 Office 页图链 | **可承接显式本地导出**。上述文档由匹配后端导出 PDF，再由 Poppler 生成 PNG 或 JPG。Calc 按其整工作簿打印设置分页 | M1、M2 |
| `file_convert` PDF → 页图 | PDF 直接经本地 Hayro 输出 PNG/JPG。支持 1 基 `indexes` 或 `beginPage`/`endPage`，返回 `renderedPageMap` | **可承接**。FileForge 以 `--pages` 接收编号和闭区间，按 `--to png\|jpg` 出图，以 `outputs[].source_page` 映射宿主页号。页图质量依不同栅格器验证 | M1、M2 |
| `file_convert` XLSX 指定表或区域 → PDF | `sheet` 按精确表名选择，`range` 可限定 A1 打印区域。只走本机 Excel，回执明确输出该表全部打印页 | **可承接显式本地导出**。`render --backend libreoffice --sheet NAME [--range A1:B8]` 打印可见表，支持 PDF、PNG 和 JPG。分页由 Calc 决定，接入时需对照 Microsoft Excel 的效果 | M1、M2 |
| `file_convert` MD/TXT、HTML → PDF/页图 | HTML 无头浏览器打印。MD/TXT 的页图先用托管 Pandoc 转 HTML，再以源目录为基址打印；MD/TXT → PDF 的矩阵另走 Pandoc 生成 DOCX 后交给 Office | **部分**。MD/TXT/HTML 可先通过 `reformat` 生成 DOCX，再走 `render`。此组合采用文档布局。浏览器 CSS、相对资源和原始 HTML 打印仍由专门后端处理 | M1、M2 |
| `file_convert` 旧 Office → OOXML、DOCX/MD/HTML 互转 | DOC/PPT/XLS 到同家族 OOXML，Windows Office/macOS AppleScript 与矩阵允许的云服务。MD/HTML/DOCX 的部分路线使用托管 Pandoc | **部分**。`reformat` 支持 LibreOffice 的 DOC/RTF → DOCX、XLS → XLSX、PPT → PPTX，以及 Pandoc 的 MD/HTML/TXT → DOCX、DOCX → MD/HTML/TXT、MD ↔ HTML、HTML → TXT 和 TXT → HTML。只暂存源文件，资源或格式可能省略。MiWork 的同格式复制仍由宿主承担。FileForge 另有纯 Rust 的文本、表格和 OOXML 存储内容转换 | M1、M2 |
| `file_convert` PDF → DOCX | 矩阵仅声明云 `toWord`，客户端没有本机排版恢复链 | **部分**。`reformat` 可将完整且可解码的 PDF 文本层经惰性 Markdown 写入 DOCX，回执标记 `stored_pdf_text_only_no_layout`。页码范围、布局、表格与图像均无重建。需要 OCR、存在未知字形或文本桥接拒绝的文件不会生成产物 | M1、M3 |
| `file_convert(engine=auto\|local\|remote)` 云转换 | `auto` 按矩阵与失败类型尝试后端；`local` 跳过云；`remote` 跳过本地。中文市场可签名直传，国际市场无该咪鼠云转换端口 | **宿主**。FileForge 渲染明确指定本地后端。宿主负责出网授权、路由和取消、错误分类、工作区准入及产物登记。旧名 `office_export_pdf`、`doc_to_images` 在执行期映射到 `file_convert` | M1、M3 |
| `workbook_recalculate`、`office_patch`、办公技能创作 | 复算通过 Microsoft Excel 生成新副本；补丁通过版本化定位和技能脚本执行，覆盖原件需 `fileChangeToken`。从零创作由办公技能承担 | **宿主**。FileForge 提取公式文本、元数据和已存缓存；表格转文本或 XLSX 生成不执行公式，也无与宿主编辑版本匹配的补丁入口 | M4 |

咪鼠转换端口向 `/api/v3/fileConvert/{toWord,toExcel,toPpt,toPdf,toImg}` 发送 multipart，包含文件、每次重算的 `sign` 和可选选页字段。客户端以业务状态 `10010` 及返回路径为成功依据，再下载二进制并登记。页图服务响应只带 URL，宿主将请求页序与返回文件数核对后生成页码映射。该链路的可用性、服务端引擎版本和版式质量需要另外验收。 [FileForge 渲染与回执](integration-contract.md#二页图与-pdf-渲染)

## 文档、表格和 OCR 读取

| MiWork 入口或路线 | 实际实现 | FileForge 覆盖与接入边界 | MiWork 证据 |
| --- | --- | --- | --- |
| `doc_read(mode=text)`、`read_file` 文档分支 | 走 `miwork-doc-extract`。AnyDoc 读 Office、ODF、RTF、EPUB 等；PDF 走 pdf-inspector。MiWork Agent 白名单还含 `xlsb`、宏启用及模板等扩展 | **部分**。FileForge 的 `document` 可承接主流存储正文读取并返回来源、页/节、警告和损失。可选只读 MCP 的 `fileforge_document` 要求 `accept_stored_content:true`，按需用 `include_sections:true` 返回分段。XLSB、宏启用 OOXML、受保护文件，以及演讲者备注、故事和 PDF 通用表格识别仍有差距（CLI 的显式框线表格模式只覆盖有界子集） | M5 |
| `pdf_read` | 缺省读取正文，`probe` 给抽样类型线索，已配置 FileForge 时 `info` 查页数，`text` 加 `pages` 选读原页 | **已接入可选本地 worker**。显式新路线返回总页数、源页、逐页正文及 OCR 或解码失败状态。缺省全文的旧接口由 MiWork 原读取器继续提供。FileForge CLI 另支持分页 Markdown 与框线表格报告及 XLSX。 | M5 |
| `doc_read(mode=workbook/range/find/objects/styles)` | XLS/XLSX/CSV/TSV 查询可指定工作表、范围、表名、定义名称、列、字面值/公式搜索和游标。CSV 支持多编码、分隔符与坏行报告，XLSX 可读存储样式 | **部分**。FileForge 的 XLSX 有稀疏结构、选表、A1 范围、公式与有限数字格式声明，XLS 读取字符串公式缓存，CSV/TSV 可显式选择 UTF-8、UTF-16LE/BE、GBK、GB18030 及逗号、分号、制表符、竖线。MiWork 的对象/样式查询、游标、坏行报告和匹配语义仍需独立接口 | M5、M6 |
| `doc_read(mode=outline/locate)` | 依格式包装结构查询或技能 inspect，返回用于后续编辑的 `fileVersion` 与定位信息 | **部分**。FileForge 提供 DOCX 标题和区块续读，以及 PPTX/XLSX 目录。FileForge 的原件哈希和读取坐标用于核对同一来源，MiWork 继续签发用于编辑的 `fileVersion`。 | M4、M5 |
| `ocr(mode=accurate/angle/table/formula)`、`inspect_image` | 图片 OCR 在本地解码与验证后按产品配置走咪鼠签名接口，或使用 ModelHub 多模态 Responses。国际包的 Agent OCR 限于基础图片文字读取；`inspect_image` 的视觉理解另走模型链路 | **宿主**。FileForge 可提供本地图片探测和转换。文字识别、表格和公式识别、视觉模型及服务路由由宿主负责 | M7 |
| `ocr(mode=file)` | 扫描 PDF Agent OCR 调用咪鼠 `fileOcr`，multipart 上限 20 MiB。`pdf` 别名或 PDF 路径可切入该模式。ModelHub 的 Agent 图片 OCR 不直接收 PDF；允许咪鼠回退且具备权限时由咪鼠处理 | **宿主**。FileForge 报告缺少文本层的页，可按页输出 PNG/JPG，宿主决定是否以及如何执行文字识别 | M7 |
| `web_fetch` 下载文档分支 | 对完整且有界的 HTTP 文档响应本地抽取，返回 `needsOcr`、页数和覆盖信息。HTML 抓取、Jina 与中文市场 webParser 是独立的网络路由 | **部分**。已准入的本地文档可交给 FileForge。网络请求、重定向、凭据、下载大小和 HTML 正文抽取仍归宿主 | M8 |

咪鼠图片 OCR 的客户端路径为 `/api/v3/aigc/ocr/{accurate,ocrAngle,table,formula}`，PDF 走同组 `fileOcr`。MiWork 可在允许的渠道上以结构化服务错误报告鉴权、配额、限流和不可用状态。FileForge 的 `needs_ocr` 表示文本层情况，本身不代表识别服务状态。 [FileForge 文本读取契约](stored-text-extraction.md)

FileForge 已补 RTF 常见 CJK 代码页和 ODS 缺少显示段落时的存储值回退。视觉导出和可编辑格式转换通过 CLI 显式调用，OCR 与模型由宿主执行。 [FileForge MCP 合同](mcp-stdio.md)

## 知识工作台与旧 Wiki

| MiWork 入口或路线 | 实际实现 | FileForge 覆盖与接入边界 | MiWork 证据 |
| --- | --- | --- | --- |
| 工作台原件观察、原生 profile、结构化 table query | 宿主分别安装 text-window、profile、CSV/TSV table-query 端口，先按来源 ID 与当前权限准入，再从原件读取。结构 profile 和查询结果各有预算 | **部分**。FileForge 可提供原件类型、SHA-256、UTF-8 字节窗口、字面量查找、表格和文档结构。MiWork 对同一打开对象的复核、来源授权、表格查询合同和证据 ID 仍需保留 | M9 |
| 知识正文抽取与缓存 | 文字文件按 UTF-8 读取，二进制经宿主注入 `HostDocExtractor`。资源超限、无文字、无效文件与需 OCR 分开处理。证据按原件哈希、抽取器身份和来源修订结算 | **部分**。FileForge 可为文档抽取端口供给正文和可审计诊断。调用方需将 `needs_ocr`、输入损失、合法空正文及无效文档分别映射，并使用新的抽取器缓存身份 | M9、M10 |
| 知识工作台显式 PDF OCR | 处理策略与来源权限准许时，调用单独的 OCR 端口。咪鼠可发原 PDF，ModelHub 先由本地 Hayro 完整生成有界 PNG，再要求逐页、按序、完整 OCR。自动/规划处理遇到需 OCR 时可只保存基础处理状态 | **部分**。FileForge 提供页码证据和可信文件的本地栅格。识别执行、权限、传输授权、账号一致性及证据归档继续归 MiWork | M9、M10 |
| 知识索引、检索、摘要生成与远程知识 | 本地工作台管理项目、租户、来源分类、证据、索引、引用及模型策略。旧 `local_wiki_*` 依宿主许可暴露，远程知识另有 Cognexus MCP 和市场/feature 路由 | **宿主**。FileForge 的文件级读取、搜索和转换可供这些服务消费。租户隔离、知识持久化、向量/图检索、模型调用、配额和引用语义留在知识服务 | M9、M10、M11 |

## 接入优先级

1. 先冻结 `document`、`render` 和 `reformat` 的适配合同，核对工具错误、1 基页码、文本完整性及产物登记。对需 OCR、部分内容、合法空文档、超预算分别做回归。
2. 在目标系统验证 Excel 整工作簿与选区打印的字体、纸张、分页和图像差异。MD/HTML 的浏览器版式继续走宿主路线。 [本地跨平台验收](platform-local-validation.md)
3. 让智能体可通过能力报告选择新增路线。工作区路径、上传审批和产物归属仍由宿主控制。 [FileForge MCP 合同](mcp-stdio.md)

需要恢复 PDF 版式的 DOCX 转换仍走 MiWork 云路线，保真程度需要实测。结构化表格/公式识别和多模态看图也由 MiWork 服务提供。MiWork 继续控制服务选择、凭据、上传、失败回退和产物归属。

## 可编辑格式转换的验证

Windows 实测使用 LibreOffice 25.8.7.2 和 Pandoc 3.2。对两份 DOC、一份 XLS 和一份 PPT 验证了升级产物，对四份 DOCX 分别验证了 MD 和 HTML 输出，另用自制的 RTF、MD、HTML 验证 DOCX 写入。15 次转换均通过产物检查。OOXML 使用独立 ZIP CRC 和主 XML 部件校验，并核对源文件、产物哈希及 `manifest.json`。这些检查证明文件格式和回执一致，版式或全部内容保留仍需逐份验收。

另以中英混排合成样本验证 TXT → DOCX → TXT、TXT → HTML、MD ↔ HTML、HTML → TXT。核对了产物哈希、中文及 TXT 字面标记的保留。

另将 83 份真实 PDF 逐一尝试转换为仅保留文字的 DOCX。79 份通过输出结构和哈希验证，2 份有待 OCR 页，1 份存在无法解码的字形，1 份的 PDF 文本层含 Word XML 无法表示的 NUL 字符。合成 PDF 回归验证了 Markdown 链接、HTML 和反引号按原文进入 DOCX，无新增外部关系。混合页、无文本层和损坏文件均在发布前拒绝。

Excel 渲染使用 1 份 XLS 和 4 份 XLSX，确认 60 张 PNG 与 5 张 JPG。打印页来自 LibreOffice Calc 的布局。当前已实现 XLSX 精确可见表/A1 区域打印；该条 Windows 历史统计未覆盖新增选择能力，后续合同与 macOS 实测见[渲染接入](integration-contract.md#二页图与-pdf-渲染)和[质量复测](quality-validation-20261110.md)。


真实语料的已知对照是 138 件样本的存储读取。其中 133 件成功，3 件容器未识别，2 件临时文件被排除。Word/PPT 共 11 件有效样本，4 份 PPTX 共 50 张幻灯片，均约为 16:9 且无隐藏页。这批语料适合验证中文、表格和嵌入图像。隐藏页和 4:3 已用合成夹具覆盖，复杂图表仍需专门验收。 [存储读取证据](stored-text-extraction.md#九测试证据) · [PPTX 画质对照实验](../experiments/pptx-render-fidelity/README.md)

## MiWork 源码证据

下列路径相对上述 MiWork 提交根目录。

| 编号 | 路径与关注点 |
| --- | --- |
| M1 | `crates/miwork-office/src/convert/matrix.rs` 的 `lookup_route`，`crates/miwork-product-shell/src/office_toolkit/file_convert.rs` 的工具 schema、`execute_route`、精确选表和产物登记 |
| M2 | `crates/miwork-product-shell/src/office_toolkit/engines/{pages,office,soffice,pandoc,browser}.rs` 的本机执行，`docs/04-modules/18-office-toolkit/01-overview.md` 的宿主和平台契约 |
| M3 | `crates/miwork-office/src/cloud.rs` 的 `OfficeCloudPort` 和 endpoint，`crates/miwork-product-shell/src/office_toolkit/{mod.rs,engines/cloud.rs,package_input.rs}` 的市场、页图和准入，`src-tauri/src/tools/registry.rs` 的兼容旧名 |
| M4 | `crates/miwork-product-shell/src/office_toolkit/{workbook,minimal_edit}.rs` 的复算、定位、版本和补丁 |
| M5 | `crates/miwork-product-shell/src/office_toolkit/tools.rs` 的 `DocRead` 和 `PdfRead`，`crates/miwork-doc-extract/src/lib.rs` 的 `ExtractOptions` 和 `ExtractResult`，`crates/miwork-util/src/doc_exts.rs` 的白名单，`src-tauri/src/tools/fs/read.rs` 的文档分支 |
| M6 | `crates/miwork-doc-extract/src/spreadsheet.rs` 的表格查询，`docs/04-modules/18-office-toolkit/02-spreadsheet-operations.md` 的结构化合同 |
| M7 | `crates/miwork-tools-mimouse/src/ocr_tool.rs` 的市场和后端路由，`crates/miwork-mimouse/src/{ocr,modelhub_media}.rs` 的云调用，`src-tauri/src/tools/inspect_image.rs` 的看图工具 |
| M8 | `src-tauri/src/tools/web/{fetch,document}.rs` 的下载、分流和正文抽取，`crates/miwork-mimouse/src/plugins.rs` 的 webParser |
| M9 | `crates/miwork-product-shell/src/knowledge_workspace.rs` 的端口组装，`crates/miwork-product-shell/src/knowledge_workspace/source_readers.rs` 的原件读取，`crates/miwork-knowledge-workspace/src/processing.rs` 的策略与证据 |
| M10 | `crates/miwork-product-shell/src/llm_wiki/host_extractor.rs` 的抽取器版本与错误映射，`crates/miwork-product-shell/src/knowledge_workspace/{document_ocr,pdf_ocr_render,run_binding}.rs` 的 OCR、权限与模型策略 |
| M11 | `AGENTS.md` 的知识 owner 和发行 feature，`docs/04-modules/13-knowledge/08-host-integration.md` 的宿主接入，`src-tauri/src/knowledge_remote/tools.rs` 的远程工具 |
