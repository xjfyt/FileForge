# FileForge 对 MiWork 文件处理能力的覆盖

FileForge 当前能力见[能力总览](capabilities.md)以及当前构建的 `capabilities`。MiWork 的基线审计与后续显式接入分别记录源码证据。

审计日期 2026-11-10。MiWork 对照基线为本地相邻仓库提交 `9d1238acff1e7265552b7992cedf3bf47d708c01`，依据已注册工具、执行路由、格式读取器和宿主接线。云端部分记录客户端实现的请求与回执契约，本轮没有调用生产服务或上传样本。

2026-11-13 的本地接入以 MiWork `c2001c8c` 为基线增加了可选 FileForge worker。设置 `MIWORK_FILEFORGE_EXE` 后，`pdf_read(mode=info)` 查询验证页数、源 SHA-256 和可选样本。`pdf_read(mode=text,pages="1,3-5")` 返回待 OCR 页、失败页与逐页正文，可传 `expectedSha256` 验证源版本。旧正文和 probe 入口沿用原实现。按回执页号使用 `file_convert(engine=local,indexes)` 出图时，也可传同一摘要再调用图片 OCR。框线表可由 FileForge `pdf-tables-xlsx` 生成工作簿。 [接入与验收计划](proposals/agent-document-processing.md)

2026-11-20 的本地接入在 MiWork 工作树增加显式 PDF 页图、DOCX 正文和 XLSX 静态命名范围分页。以上入口使用管理员配置的本地 FileForge。省略 `engine` 或 `backend` 时仍使用原有自动转换或默认读取。适配源码见 M14–M16。

2026-11-30 的 Windows x64 开发核心已验证 PPTX 页图。`auto` 和 `local` 优先调用支持 `render --backend deckcraft-native --original-slides` 的 FileForge。`local` 在无可用 FileForge 时可走本机 PowerPoint COM 和 Hayro。真实模型任务在两个隔离实例均交付了原第 2 页（隐藏）与第 4 页 PNG，并核对了回执映射、产物 SHA-256 和源文件未改。FileForge 与 PowerPoint 的图表字体和自动刻度有差异。MiWork 的自动安装目录需要通过分发审查的平台资产。

MiWork 对接 `deckcraft-native` 时可核对回执和清单的 `font_check`。遇到缺失字体族请复查对应批次的页图，留意断行和遮挡。字段缺省或为 null 表示没有该项诊断，兼容旧 worker 时不要据此报告字体齐全。

0.0.5 的宿主 `full` 源码候选为 MiWork 的 DOCX → PDF 调用启用 `word-render-native`。接入时在实际 worker 的 `capabilities.rendering.native_office` 中核对 `wordcraft-native`、`available=true` 及对应的 `from`、`to`。仅有外部 `wordcraft` 或可用的 DOCX 正文读取仍可能收到 `render_backend_unavailable`。用 [原生渲染合同](integration-contract.md#二页图与-pdf-渲染) 核对清单、源摘要与 PDF，中文字体和分页另行验收。源码候选不改变已安装程序或分发状态。

FileForge CLI 新增可选的 Rust Word/PPTX 排版、静态 HTML 到 Word、以及 Linux x2t 旧 Office 升级。它们可按能力报告显式选用，当前 MiWork 的 `MIWORK_FILEFORGE_EXE` 调用列表仍以实际宿主代码为准。x2t 应由宿主另行管理安装目录和进程权限。 [桌面 Office 转换组件](desktop-office-runtime.md)

FileForge 的常规构建提供原生文档转换、MiWork 兼容 profile 和 Markdown → Pandoc JSON。直接调用 `fileforge reformat`。部署、宿主切换和跨平台验收见 [实施计划](proposals/2026-12-07-weavon-pandoc-migration.md)。

表中的「可承接」指同一类本地操作可用 FileForge 实现，仍需适配宿主的参数与回执。「部分」指仅覆盖明确列出的格式、输出或语义。「宿主」指产品权限、第三方服务或业务状态仍由 MiWork 负责。

## Pandoc 3.10 兼容边界

| 能力 | 当前 FileForge 和 MiWork 行为 |
| --- | --- |
| 常用文档互转 | 中文版 MiWork 优先使用 FileForge。标准 CLI 提供 16 条原生转换路线，具体组合以能力表为准。旧 worker、未声明的路线可使用已安装的 Pandoc。外部 Office、浏览器和云服务按各自路由处理。 |
| Word 技能的 Markdown 解析 | 使用 FileForge 生成 Pandoc 文档树，Word 模板和样式由技能应用。三个市场均验证无 Pandoc 生成及旧版回退。 |
| 输出保真 | Windows x64 对照 175 份源、316 次转换。312 个产物通过技术校验，305 个规范化正文一致，255 个 AST 一致。复杂公式、强调和 VML 文本框顺序仍有差异，远程资源按受限文件策略处理。正文和 AST 一致无法证明版式、分页或逐字节一致。 |
| 通用 Pandoc 工作流 | 本机 Pandoc 3.10 的输入、输出格式枚举分别为 51、75 项。EPUB、LaTeX 等通用格式互转、Lua/外部过滤器、CSL 文献处理、任意模板和 Pandoc 的 PDF 排版参数仍需 Pandoc 的相应工作流。FileForge 自有的存储内容提取和版式转换各自遵循所声明的能力。 |
| 发布切换 | Windows x64 已验证本地候选。其他平台最终发行包、许可分发审查和新 FileForge 运行时供给仍是停止 Pandoc 默认供给的发布前置。 |

格式枚举取自仓库用于对照的 Pandoc 3.10 可执行文件；参数语义见 [Pandoc 官方手册](https://pandoc.org/MANUAL.html)。实际样本、宿主、打包和回退证据见 [实施与验收记录](proposals/2026-12-07-weavon-pandoc-migration.md#七整合到-fileforge-的常规发行)。

## 转换、渲染与写入

| MiWork 入口或路线 | 实际实现 | FileForge 覆盖与接入边界 | MiWork 证据 |
| --- | --- | --- | --- |
| `file_convert` Office → PDF | Word、演示和 Excel 家族优先 Office 自动化，其次探测到的 LibreOffice；可按市场走云 `toPdf`。Windows 隐藏独立 Microsoft Office 实例；macOS PDF 导出另有 AppleScript 路线 | **可承接显式本地导出**。LibreOffice 后端支持 DOC/DOCX/PPT/PPTX/XLS/XLSX/RTF/ODF 家族，另可选择 WordCraft 或 DeckCraft 的指定格式。Microsoft Office 实例管理和云回退由宿主处理，引擎、字体、分页和版式须独立验收 | M1、M2 |
| `file_convert` Office → 页图 | PPTX 优先 FileForge，Windows 在适用时由隐藏 Office 导 PDF 后用 Hayro。云端 `toImg` 由选路参数和市场控制。WPS 安装探测不代表可隔离的 Microsoft Office 实例 | **已接入 PPTX 原页导出**。其他 Office 样式及相关格式可按文件和环境显式调用合适的 FileForge 后端。配置有 LibreOffice 的原生 PDF 构建可用 LibreOffice 排版加 Hayro 出图。Calc 按工作簿打印设置分页 | M1、M2、2026-11-30 Windows x64 开发核心实测 |
| `file_convert` PDF → 页图 | 默认本机路线直接通过 Hayro 输出 PNG/JPG。显式 `engine=fileforge` 可读整份，或用一基 `indexes` 或成对的 `beginPage`/`endPage` 选页。可传 `expectedSha256`，成功返回 `renderedPageMap` | **已接入显式本地 worker**。FileForge 需带 `pdf-render-native`，用 `render --backend hayro` 在 worker 进程内处理 PDF。宿主核验清单、页序、格式、尺寸和产物摘要，之后发布并登记产物。[原生 PDF 页图契约](integration-contract.md#原生-pdf-页图) | M1、M2、M14 |
| `file_convert` XLSX 指定表或区域 → PDF | `sheet` 按精确表名选择，`range` 可限定 A1 打印区域。只走本机 Excel，回执明确输出该表全部打印页 | **可承接显式本地导出**。`render --backend libreoffice --sheet NAME [--range A1:B8]` 打印可见表，支持 PDF、PNG 和 JPG。分页由 Calc 决定，接入时需对照 Microsoft Excel 的效果 | M1、M2 |
| `file_convert` MD/TXT、HTML → PDF/页图 | HTML 走无头浏览器打印。中文版 MD/TXT → 页图优先由 FileForge 生成 HTML 片段，再以受限的源目录为基址打印。MD/TXT → PDF 优先由 FileForge 生成 DOCX，再交 Office 排版。缺少兼容 worker 时可回退到已安装的 Pandoc | **已接入中间转换**。浏览器打印、Office 排版和 PDF 栅格化沿用现有引擎及页图合同。FileForge CLI 也可逐步执行 `reformat` 和 `render`，其排版结果取决于实际选择的渲染后端 | M1、M2、M17 |
| `file_convert` 旧 Office → OOXML、DOCX/MD/HTML 互转 | DOC/PPT/XLS 到同家族 OOXML，Windows Office/macOS AppleScript 与矩阵允许的云服务。中文版的受支持文档互转优先使用 FileForge，缺少兼容 worker 时可使用已安装的 Pandoc | **已接入受支持的文档互转**。FileForge 以原生路线处理支持的 MD、TXT、DOCX、HTML 和 RTF 组合。二进制 DOC/XLS/PPT 到 OOXML 可继续选 FileForge 支持的相应 Office 后端。MiWork 的同格式复制由宿主承担。FileForge CLI 的 `pptx-slice` 可独立生成可编辑 PPTX 选页并返回原页编号 | M1、M2、M17 |
| `file_convert` PDF → DOCX | 矩阵仅声明云 `toWord`，客户端没有本机排版恢复链 | **部分**。`reformat` 可将完整且可解码的 PDF 文本层经惰性 Markdown 写入 DOCX，回执标记 `stored_pdf_text_only_no_layout`。页码范围、布局、表格与图像均无重建。需要 OCR、存在未知字形或文本桥接拒绝的文件不会生成产物 | M1、M3 |
| `file_convert(engine=auto\|local\|remote)` 云转换 | `auto` 按矩阵与失败类型尝试后端；`local` 跳过云；`remote` 跳过本地。中文市场可签名直传，国际市场无该咪鼠云转换端口 | **宿主**。FileForge 渲染明确指定本地后端。宿主负责出网授权、路由和取消、错误分类、工作区准入及产物登记。旧名 `office_export_pdf`、`doc_to_images` 在执行期映射到 `file_convert` | M1、M3 |
| `workbook_recalculate`、`office_patch`、办公技能创作 | 复算通过 Microsoft Excel 生成新副本；补丁通过版本化定位和技能脚本执行，覆盖原件需 `fileChangeToken`。从零创作由办公技能承担 | **宿主**。FileForge 提取公式文本、元数据和已存缓存；表格转文本或 XLSX 生成不执行公式，也无与宿主编辑版本匹配的补丁入口 | M4 |

咪鼠转换端口向 `/api/v3/fileConvert/{toWord,toExcel,toPpt,toPdf,toImg}` 发送 multipart，包含文件、每次重算的 `sign` 和可选选页字段。客户端以业务状态 `10010` 及返回路径为成功依据，再下载二进制并登记。页图服务响应只带 URL，宿主将请求页序与返回文件数核对后生成页码映射。该链路的可用性、服务端引擎版本和版式质量需要另外验收。 [FileForge 渲染与回执](integration-contract.md#二页图与-pdf-渲染)

MiWork 的显式 PDF 页图在本机按 Hayro 0.8.0、白底、最长边 1600 像素、最多放大两倍、JPEG 质量 90 处理。源输入最多 64 MiB、5000 个原页、一次最多 256 个选中页。总预算为 2.56 亿像素和 128 MiB 产物，宿主另核验每页最多 16 MiB，清单最多 1 MiB。宿主可按取消信号或 90 秒时限结束 worker。FileForge CLI 还提供独立的 `batch-render --backend hayro`，逐文件返回结果和预算用量。 [原生 PDF 页图契约](integration-contract.md#原生-pdf-页图) · [批量页图契约](integration-contract.md#批量正文和页图)

## 文档、表格和 OCR 读取

| MiWork 入口或路线 | 实际实现 | FileForge 覆盖与接入边界 | MiWork 证据 |
| --- | --- | --- | --- |
| `doc_read(mode=text)`、`read_file` 文档分支 | 走 `miwork-doc-extract`。AnyDoc 读 Office、ODF、RTF、EPUB 等；PDF 走 pdf-inspector。MiWork Agent 白名单还含 `xlsb`、宏启用及模板等扩展 | **部分**。FileForge 的 `document` 可承接主流存储正文读取并返回来源、页/节、警告和损失。MiWork 本地实验入口 `doc_read(backend=fileforge)` 已接 PPTX 正文和备注，可用 `slides` 指定原页并核对源摘要。`read_file` 和默认 `doc_read` 继续走现行读取器。可选只读 MCP 的 `fileforge_document` 要求 `accept_stored_content:true`，按需用 `include_sections:true` 返回分段。XLSB、宏启用 OOXML、受保护文件、其他文档辅助故事和 PDF 通用表格识别仍有差距；CLI 的显式框线表格模式只覆盖有界子集 | M5 |
| `doc_read(mode=text,backend=fileforge)` 的 DOCX | 读取存储正文，可传 `expectedSha256`。宿主返回正文、忠实度、源摘要及诊断 | **已接入显式本地 worker**。FileForge 用 `document --docx-body --no-sections` 读取同一份已校验字节。直接调用 worker 时可保留独立 `Body` 节，并复用返回摘要查询标题或区块。支持受限正文段落和表格。[DOCX 正文契约](docx-extraction.md#校验来源后读取正文) | M5、M15 |
| `pdf_read` | 缺省读取正文，`probe` 给抽样类型线索，已配置 FileForge 时 `info` 查页数，`text` 加 `pages` 选读原页 | **已接入可选本地 worker**。显式新路线返回总页数、源页、逐页正文及 OCR 或解码失败状态。缺省全文的旧接口由 MiWork 原读取器继续提供。FileForge CLI 另支持分页 Markdown 与框线表格报告及 XLSX。 | M5 |
| `doc_read(mode=workbook/range/find/objects/styles)` | XLS/XLSX/CSV/TSV 查询可指定工作表、范围、表名、定义名称、列、字面值/公式搜索和游标。CSV 支持多编码、分隔符与坏行报告，XLSX 可读存储样式 | **部分**。FileForge 的 XLSX 有稀疏结构、选表、A1 范围、公式与有限数字格式声明。XLS 读取字符串公式缓存，CSV/TSV 支持显式编码与分隔符。工作簿目录、对象/样式查询、查找、CSV 坏行报告和普通范围查询沿用宿主路线 | M5、M6 |
| `doc_read(mode=range,backend=fileforge,name)` 的 XLSX | 读取单表静态定义名称，支持精确 `sheet`、`columns`、`cursor`、`expectedSha256` 和分页预算 | **已接入显式本地 worker**。`office-inventory --include-defined-names` 提供名称目录，`extract --name` 解析作用域、校验整本并返回稀疏选区。分页时 worker 只返回本页存储格和所需公式锚点，MiWork 再核验窗口并映射既有单元格合同。 [XLSX 分页契约](xlsx-extraction.md#分页返回名称选区) | M6、M16 |
| `doc_read(mode=outline/locate)` | 依格式包装结构查询或技能 inspect，返回用于后续编辑的 `fileVersion` 与定位信息 | **部分**。FileForge 提供 DOCX 标题和区块续读，以及 PPTX/XLSX 目录。FileForge 的原件哈希和读取坐标用于核对同一来源，MiWork 继续签发用于编辑的 `fileVersion`。 | M4、M5 |
| `ocr(mode=accurate/angle/table/formula)`、`inspect_image` | 图片 OCR 在本地解码与验证后按产品配置走咪鼠签名接口，或使用 ModelHub 多模态 Responses。国际包的 Agent OCR 限于基础图片文字读取；`inspect_image` 的视觉理解另走模型链路 | **宿主**。FileForge 可提供本地图片探测和转换。文字识别、表格和公式识别、视觉模型及服务路由由宿主负责 | M7 |
| `image_measure(op=pixel_diff/dominant_colors/crop)` | 本地测量工作区图片，差异返回分区和热图，主色返回颜色和占比，裁剪可放大 | **部分**。`image pixel-diff --comparison-profile miwork` 采用 8×8 网格、至多 6 个差异区和按需三角对齐，`image dominant-colors` 默认返回至多 5 种主色，`image measure-crop` 可裁剪并放大 1–8 倍。FileForge 有界准入 PNG/JPEG/WebP/BMP/GIF，GIF 使用逻辑画布首帧并返回帧回执，每源上限 4,194,304 像素。MiWork 测量与裁剪的源像素上限分别为 16M 和 64M。两者的解码归一化、很小的网格和越界处理也有差别。MiWork 负责参数适配、文件授权和产物登记。[图像测量合同](image-measurement.md) | M12 |
| 微信聊天导出 ZIP transcript | `miwork-doc-extract::extract_bytes` 优先尝试微信解析器，能从其他有合法消息头的 TXT 提取并保留多个来源 | **部分**。FileForge `wechat-export` 显式读取已知名称、保留独立会话与源摘要，有独立的 ZIP 和文本上限。通用 `document` 和媒体载荷处理仍沿各自路线。[聊天导出合同](wechat-export.md) | M13 |
| `ocr(mode=file)` | 扫描 PDF Agent OCR 调用咪鼠 `fileOcr`，multipart 上限 20 MiB。`pdf` 别名或 PDF 路径可切入该模式。ModelHub 的 Agent 图片 OCR 不直接收 PDF；允许咪鼠回退且具备权限时由咪鼠处理 | **宿主**。FileForge 报告缺少文本层的页，可按页输出 PNG/JPG，宿主决定是否以及如何执行文字识别 | M7 |
| `web_fetch` 下载文档分支 | 对完整且有界的 HTTP 文档响应本地抽取，返回 `needsOcr`、页数和覆盖信息。HTML 抓取、Jina 与中文市场 webParser 是独立的网络路由 | **部分**。已准入的本地文档可交给 FileForge。网络请求、重定向、凭据、下载大小和 HTML 正文抽取仍归宿主 | M8 |

显式 DOCX 读取上限为 64 MiB 源字节及 30 秒 worker 运行时间。MiWork `maxBytes` 计量最终 JSON，默认 48 KiB，可设 4096–524288 字节。`--docx-body` 的 `docx_subset` 提示限于正文投影，源摘要和实际诊断保留。遇到兼容性省略，回执以 `lossy_partial_content` 和 `losses` 标明，普通正文返回 `body_text_only`。正文回执超限时返回显式错误。 [DOCX 正文契约](docx-extraction.md#校验来源后读取正文)

当宿主和 worker 均支持[正文修订视图](docx-extraction.md#选择正文修订视图)时，`doc_read(mode=text,backend=fileforge)` 的 `revisionView` 对应 CLI 的 `--revision-view accepted` 或 `--revision-view rejected`。核对返回的 `revision_view`，用同一 `expectedSha256` 比较两次投影。此参数只读段内简单插入和删除，不能用于写回修订。省略参数时沿用原正文读取合同。

显式 XLSX 查询也受 64 MiB 源字节和 30 秒 worker 时限限制。定义名称和表名区分大小写，均限 1024 UTF-8 字节。指定表时先查该表局部作用域，再查工作簿作用域并核对目标表。省略表时名称须在所有作用域中唯一。CLI 每页可选 1–2000 个存储格，零基偏移最大 100000，每页复查完整工作簿，工作簿存储格上限也是 100000，JSON 上限为 16 MiB。

MiWork 每页默认至多返回 100 项并使用 48 KiB 最终 JSON，可分别设 1–2000 项及 4096–524288 字节。`maxScanCells` 可设 1–2000000，默认 250000，每次新 worker 窗口仍受上述 2000 格限制。`columns` 最多 256 个一基列号（1–16384），列筛除的存储格也计入扫描，可得到空页和有效续读游标。游标绑定源路径、SHA-256 和查询，续页省略 `expectedSha256` 时仍按游标核验。旧的整选区游标保持读取兼容。

在 XLSX 原始回执中，FileForge 保留普通公式、共享或数组锚点与跟随格元数据，以及已存缓存。页外锚点仅提供解释所需的公式，省略对应的值与样式。MiWork 用已核验的前置共享锚点展开兼容公式，数组公式保留锚点和已存成员值语义。缓存缺失明确标记，已有缓存的计算时间未知。无法按既有合同解释的公式或格式元数据返回 `FILEFORGE_XLSX_UNSUPPORTED`。 [公式契约](xlsx-extraction.md#共享与数组公式元数据)

咪鼠图片 OCR 的客户端路径为 `/api/v3/aigc/ocr/{accurate,ocrAngle,table,formula}`，PDF 走同组 `fileOcr`。MiWork 可在允许的渠道上以结构化服务错误报告鉴权、配额、限流和不可用状态。FileForge 的 `needs_ocr` 表示文本层情况，本身不代表识别服务状态。 [FileForge 文本读取契约](stored-text-extraction.md)

FileForge 已补 RTF 常见 CJK 代码页和 ODS 缺少显示段落时的存储值回退。视觉导出和可编辑格式转换通过 CLI 显式调用，OCR 与模型由宿主执行。 [FileForge MCP 合同](mcp-stdio.md)

MiWork 的 `doc_read` 传 `include_notes=false`，知识抽取传 `true`。现有 `miwork-doc-extract::ExtractOptions` 明确把该字段保留为兼容字段，底层 AnyDoc 的 PPT/PPTX 解析固定附加可读的活动备注。FileForge 的合读模式提供同义的本地处理路线，默认合同行为仍由 MiWork 按入口管理。 [PPTX 备注合同](pptx-extraction.md#演讲者备注)

## 知识工作台与旧 Wiki

| MiWork 入口或路线 | 实际实现 | FileForge 覆盖与接入边界 | MiWork 证据 |
| --- | --- | --- | --- |
| 工作台原件观察、原生 profile、结构化 table query | 宿主分别安装 text-window、profile、CSV/TSV table-query 端口，先按来源 ID 与当前权限准入，再从原件读取。结构 profile 和查询结果各有预算 | **部分**。FileForge 可提供原件类型、SHA-256、UTF-8 字节窗口、字面量查找、表格和文档结构。MiWork 对同一打开对象的复核、来源授权、表格查询合同和证据 ID 仍需保留 | M9 |
| 知识正文抽取与缓存 | 文字文件按 UTF-8 读取，二进制经宿主注入 `HostDocExtractor`。资源超限、无文字、无效文件与需 OCR 分开处理。证据按原件哈希、抽取器身份和来源修订结算 | **部分**。FileForge 可为文档抽取端口供给正文和可审计诊断。调用方需将 `needs_ocr`、输入损失、合法空正文及无效文档分别映射，并使用新的抽取器缓存身份 | M9、M10 |
| 知识工作台显式 PDF OCR | 处理策略与来源权限准许时，调用单独的 OCR 端口。咪鼠可发原 PDF，ModelHub 先由本地 Hayro 完整生成有界 PNG，再要求逐页、按序、完整 OCR。自动/规划处理遇到需 OCR 时可只保存基础处理状态 | **部分**。FileForge 的单份 PDF 原生渲染可显式传 `--pdf-box-units --max-source-pages 16`，匹配按页框坐标缩放的 OCR 输入，并在选页前限制源页数。仍需传最长边、累计像素和字节预算，核对[回执和全页顺序](integration-contract.md#原生-pdf-页图)。识别执行、权限、传输授权、账号一致性及证据归档继续归 MiWork | M9、M10 |
| 知识索引、检索、摘要生成与远程知识 | 本地工作台管理项目、租户、来源分类、证据、索引、引用及模型策略。旧 `local_wiki_*` 依宿主许可暴露，远程知识另有 Cognexus MCP 和市场/feature 路由 | **宿主**。FileForge 的文件级读取、搜索和转换可供这些服务消费。租户隔离、知识持久化、向量/图检索、模型调用、配额和引用语义留在知识服务 | M9、M10、M11 |

## 接入优先级

1. 先冻结 `document`、`render` 和 `reformat` 的适配合同，核对工具错误、1 基页码、文本完整性及产物登记。对需 OCR、部分内容、合法空文档、超预算分别做回归。
2. 在目标系统验证 Excel 整工作簿与选区打印的字体、纸张、分页和图像差异。MD/HTML 的浏览器版式继续走宿主路线。 [本地跨平台验收](platform-local-validation.md)
3. 让智能体可通过能力报告选择新增路线。工作区路径、上传审批和产物归属仍由宿主控制。 [FileForge MCP 合同](mcp-stdio.md)

需要恢复 PDF 版式的 DOCX 转换仍走 MiWork 云路线，保真程度需要实测。结构化表格/公式识别和多模态看图也由 MiWork 服务提供。MiWork 继续控制服务选择、凭据、上传、失败回退和产物归属。

## 可编辑格式转换的验证

Windows 实测使用 LibreOffice 25.8.7.2 和 Pandoc 3.2。对两份 DOC、一份 XLS 和一份 PPT 验证了升级产物，对四份 DOCX 分别验证了 MD 和 HTML 输出，另用自制的 RTF、MD、HTML 验证 DOCX 写入。15 次转换均通过产物检查。OOXML 使用独立 ZIP CRC 和主 XML 部件校验，并核对源文件、产物哈希及 `manifest.json`。这些检查证明文件格式和回执一致，版式或全部内容保留仍需逐份验收。

另以中英混排合成样本验证 TXT → DOCX → TXT、TXT → HTML、MD ↔ HTML、HTML → TXT。核对了产物哈希、中文及 TXT 字面标记的保留。FileForge CLI 的原生 DOCX → HTML 可显式保留[受支持的表格跨度](docx-extraction.md#html-显式合并单元格子集)，MiWork `file_convert` 矩阵仍使用上表所列的宿主路线。

另将 83 份真实 PDF 逐一尝试转换为仅保留文字的 DOCX。79 份通过输出结构和哈希验证，2 份有待 OCR 页，1 份存在无法解码的字形，1 份的 PDF 文本层含 Word XML 无法表示的 NUL 字符。合成 PDF 回归验证了 Markdown 链接、HTML 和反引号按原文进入 DOCX，无新增外部关系。混合页、无文本层和损坏文件均在发布前拒绝。

Excel 渲染使用 1 份 XLS 和 4 份 XLSX，确认 60 张 PNG 与 5 张 JPG。打印页来自 LibreOffice Calc 的布局。当前已实现 XLSX 精确可见表/A1 区域打印；该条 Windows 历史统计未覆盖新增选择能力，后续合同与 macOS 实测见[渲染接入](integration-contract.md#二页图与-pdf-渲染)和[质量复测](quality-validation-20261110.md)。


真实语料的已知对照是 138 件样本的存储读取。其中 133 件成功，3 件容器未识别，2 件临时文件被排除。Word/PPT 共 11 件有效样本，4 份 PPTX 共 50 张幻灯片，均约为 16:9 且无隐藏页。这批语料适合验证中文、表格和嵌入图像。隐藏页和 4:3 已用合成夹具覆盖，复杂图表仍需专门验收。 [存储读取证据](stored-text-extraction.md#九测试证据) · [PPTX 画质对照实验](../experiments/pptx-render-fidelity/README.md)

2026-11-20 的 Windows worker 验证中，6 份真实 DOCX 在显式和默认 FileForge 读取下的正文及 `Body` 节完全一致，均保留 1–3 项兼容性省略记录。另对 12 份真实 PDF 的首页生成 PNG，其中 3 份还生成 JPEG，独立核对图像可解码性、格式、尺寸、原页映射和清单。上述样本均核对了源 SHA-256，原件字节保持一致。页图样本核对了产物摘要。此处记录 FileForge CLI 结果，MiWork 核心集成和目标平台发行物各有验收记录。

## MiWork 源码证据

下列路径相对 MiWork 仓库根目录。M14–M16 为当前本地适配源码。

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
| M12 | MiWork `1157ef4fe` 的 `src-tauri/src/tools/image_measure.rs`，涵盖 `crop`、`pixel_diff`、`dominant_colors`、路径授权与产物登记 |
| M13 | MiWork `1157ef4fe` 的 `crates/wechat-export/src/{lib,archive}.rs` 与 `crates/miwork-doc-extract/src/lib.rs` 的专用 ZIP 解析入口 |
| M14 | `crates/miwork-product-shell/src/office_toolkit/{file_convert.rs,engines/fileforge_pages.rs,fileforge_worker.rs}` 的显式 PDF 页图、回执核验及有界 worker |
| M15 | `crates/miwork-product-shell/src/office_toolkit/{tools.rs,fileforge_docx.rs}` 的 DOCX 参数、原件绑定与回执投影 |
| M16 | `crates/miwork-product-shell/src/office_toolkit/fileforge_xlsx.rs` 和 `crates/miwork-doc-extract/src/spreadsheet/{fileforge.rs,fileforge_paging.rs,fileforge/formulas.rs}` 的命名范围、分页与公式投影 |
| M17 | MiWork `e2e743366` 中 `crates/miwork-product-shell/src/office_toolkit/engines/{fileforge_reformat,pandoc,pages}.rs` 的转换路线、回退和回执。运行时供给以 MiWork `5b6587768` 为准 |
