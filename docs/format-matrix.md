# 格式能力矩阵

以下“识别”仅表示前缀或有限容器元数据证据，绝不表示完整文件可打开、可转换或结构合法。扩展名不参与判断。

| 返回名称 | 当前识别依据 | 结构验证 | 转换输入/输出 | 备注 |
| --- | --- | --- | --- | --- |
| `png` | PNG 8 字节签名 | 无 | 无 / 无 | 不检查块、尺寸、像素 |
| `jpeg` | `FF D8 FF` | 无 | 无 / 无 | 不解析标记、EXIF、色彩 |
| `gif` | `GIF87a` 或 `GIF89a` | 无 | 无 / 无 | 不检查帧、动画 |
| `webp` | 开头 RIFF，偏移 8 为 WEBP | 无 | 无 / 无 | 不验证容器长度 |
| `pdf` | 开头 `%PDF-`，附带有限头部版本声明证据 | 无 | 无 / 无 | 探测层只看[头部证据](pdf-inspection.md)；`extract --format pdf` / `document` 另行执行**文本层**读取（正文、页数、`needs_ocr`），仍不渲染、不 OCR、不重建版面 |
| `zip` | ZIP 前缀触发有界目录/本地头/标准 descriptor 检查，未找到完整 OOXML 家族标记 | 有限元数据检查，非完整验证 | 无 / 无 | 不解压，不验证 CRC |
| `ooxml_word` | 包标记及 `word/document.xml` 条目 | 同上 | 无 / 无 | Word 家族候选，不能区分 DOCX/DOCM/模板 |
| `ooxml_spreadsheet` | 包标记及 `xl/workbook.xml` 条目 | 同上 | 无 / 无 | 工作簿家族候选，不能区分 XLSX/XLSM/模板 |
| `ooxml_presentation` | 包标记及 `ppt/presentation.xml` 条目 | 同上 | 无 / 无 | 演示文稿家族候选，不能区分 PPTX/PPTM/模板 |
| `gzip` | `1F 8B 08` | 无 | 无 / 无 | 不解压、不检查 CRC |
| `ole2` | `D0 CF 11 E0 A1 B1 1A E1` | 有限：扇区表/链、目录条目、mini stream | 无 / 无 | 容器层无法区分 Word/Excel/PowerPoint，需读目录流 |
| `legacy_word` | OLE2 且存在 `WordDocument` 流 | 有限：FIB、片段表 | 无 / 无 | 存储正文，无版式/样式/宏 |
| `legacy_spreadsheet` | OLE2 且存在 `Workbook` 或 `Book` 流 | 有限：BIFF8 记录流、SST | 无 / 无 | 存储单元格值，公式不计算 |
| `legacy_presentation` | OLE2 且存在 `PowerPoint Document` 流 | 有限：记录树 | 无 / 无 | 仅幻灯片存储文本，跳过母版/备注 |
| `rtf` | 开头 `{\rtf` | 无 | 无 / 无 | 控制字解析；双字节代码页转义无解码表 |
| `odf` | ZIP + `mimetype` + `content.xml` | 有限：ZIP 目录、CRC、XML | 无 / 无 | 容器层无法区分 ODT/ODS/ODP，需读 `office:body` |
| `epub` | ZIP + `META-INF/container.xml` | 有限：ZIP 目录、CRC、XML | 无 / 无 | 按 OPF spine 顺序，不是 ZIP 条目顺序 |
| `utf8_text` | 探测片段为有效 UTF-8，且无特定低位控制字节 | 无 | 无 / 无 | 允许 TAB/LF/CR，不代表全文编码有效 |
| `unknown` | 其他内容或空文件 | 无 | 无 / 无 | 仍可返回探测成功 |

UTF-8 判断只检查探测片段，且没有跨读取边界补全多字节字符。一个合法 UTF-8 文件若在第 8192 字节附近截断多字节字符，也可能得到 `unknown`。该文本启发式不是 MIME 分类，也不区分 CSV、Markdown、JSON、XML、HTML 或源代码。

OOXML 家族候选要求同时存在 `[Content_Types].xml`、`_rels/.rels` 和相应主部件条目，但不会解析这些条目的 XML 或关系。多个家族主部件同时存在会被拒绝。OpenDocument（`mimetype` + `content.xml`）与 EPUB（`META-INF/container.xml`）在 OOXML 家族判定之前结算，因此不会再被笼统标成 `zip`。其他 ZIP 派生格式没有专用分类，符合受支持元数据子集时返回 `zip`。不支持或超预算的 ZIP 不降级为成功，而是拒绝。详情见[ZIP/OOXML 检查](container-inspection.md)。视频、音频、SVG、其他压缩格式等没有专用识别器；其中某些文本内容可能落入 `utf8_text`。

未显式支持的 `plan --to ...` 路线仍返回缺少引擎，目标名称本身不构成能力声明；已实现的显式规划路线见下文。新增格式时必须同时更新能力查询、这份矩阵和正反例测试。

<a id="显式-csvtsv-表格提取"></a>

## 一、显式 CSV/TSV 表格提取

`formats` 的 `extraction_formats` 列出 `text`、`csv`、`tsv`、`xlsx`、`docx`、`pptx`、`pdf`、`doc`、`xls`、`ppt`、`odt`、`ods`、`odp`、`rtf` 和 `epub`，`extraction_method` 为 `explicit_format_reader_selection`。这是独立于上表自动识别的能力；`inspect` 仍不会返回 CSV/TSV 标签，`plan` 也不执行提取。

| 提取方言 | 输入与解析 | 返回内容 | 限制 |
| --- | --- | --- | --- |
| `csv` | 显式逗号分隔，严格 UTF-8，可有初始 UTF-8 BOM | 字符串二维表，保留首行、空格、不等长行、引号内换行与公式文本 | 不猜测分隔符、编码、表头或值类型 |
| `tsv` | 显式 TAB 分隔，其余同 CSV | 同上 | 逗号作为普通数据；选错方言可能成功返回单列 |

两者只支持规定的引号与 LF/CRLF 记录语法，不代表支持所有 CSV/TSV 变体。输入最多 `min(--max-bytes, 4 MiB)`，最多 10000 行、每行 256 格、每格 65536 个解码后 UTF-8 字节；CLI JSON 报告含最终换行最多 16 MiB。超限或非法输入不返回部分表格，不写输出文件。详见[CSV/TSV 提取契约](delimited-extraction.md)。PDF/媒体和通用归档内容提取仍未接入主 CLI。

<a id="显式-xlsx-子集提取"></a>

## 二、显式 XLSX 子集提取

`extract --format xlsx` 是独立的有界 Transitional XLSX 结构化数据读取路径，支持 stored/deflated 包、共享/内联字符串、稀疏单元格、普通公式文本、受限共享/数组公式元数据、合并范围、数字格式声明及文件已有缓存。既不扩大上表 `inspect` 的验证范围，也不提供转换。

成功仅表示满足该提取子集：数字/日期保留存储文本，公式不展开、不计算、缓存新鲜度未知；样式、合并显示效果、图片、图表和排版不重现。Strict、宏启用包、外部关系、data-table 公式、加密及不支持的 ZIP/XML 特性会拒绝。未参与提取的 XML/元数据不是完整 OOXML 验证。输入最多 4 MiB、实际解压总量 32 MiB、32 工作表、100000 格、CLI JSON 16 MiB，另有 XML 和文本预算。详见[XLSX 提取契约](xlsx-extraction.md)。

共享跟随格和数组成员以 `formula_metadata` 标记，`formula` 仍为 null；数组范围另列于 `sheet.array_formulas`，不物化缺失格。每张工作表最多 1024 个共享组、128 个数组范围。共享锚点/范围歧义、数组范围重叠或成员公式冲突拒绝，不代表执行了公式语法验证。

合并范围保留在 `sheet.merged_ranges`（空时省略），每张工作表最多 1024 个；拒绝重叠、反向/越界范围或声明计数不一致。仅记录范围，不填充、删除或更改单元格，也不重现合并显示。

`workbook.number_format_metadata` 只保留数字格式声明和 cellXfs 索引映射（每工作簿各 4096 条 cellXfs/基础记录、1024 个自定义格式），检查索引/引用，不解析继承、行列默认值或区域设置，不生成有效样式或显示值，原数值/日期不变。

<a id="显式-docx-正文子集提取"></a>

## 三、显式 DOCX 正文子集提取

`extract --format docx` 返回 Transitional DOCX 已存储正文的结构块、文本和有限 Markdown，按 XML 顺序读取段落和简单矩形表格。不是可见文本或渲染：样式继承未解析，继承的隐藏文字可能被包含，生成的列表编号/项目符号可能缺失。Markdown 转义源文字并使用 HTML 表格，渲染时空白可能归一化。

直接隐藏、超出子集的编号/编号修订、修订、字段（含 HYPERLINK 字段）、嵌套链接、图片/对象、页眉页脚、脚注尾注、合并/嵌套表格等超出子集，整个提取失败，不返回部分文档。4 MiB 输入、32 MiB 总解压、10000 段落/顶层块、10000 格和 16 MiB CLI 输出限制；没有完整 OPC/OOXML 验证或 Office/PDF 视觉转换；默认提取返回报告，显式 `--to text|md` 可选择表示并配合 `--output-root/--output` 使用受限不覆盖文件输出，仍受发布与持久性限制。详见[DOCX 提取契约](docx-extraction.md)。

XLSX 支持按精确工作表名称/一基索引与 A1 矩形选择返回的稀疏格。完整工作簿仍先通过全部解析预算/检查；元数据不裁剪，区域外共享/数组锚点只返回公式上下文、不带缓存或样式。选择不是隐私边界，不填充密集表格。

DOCX 简单 `w:hyperlink` 的显示文字并入段落，目标/模式/anchor 独立保留为 `document.hyperlinks`；全局段落索引包含表格内段落，范围使用段落内 UTF-8 字节偏移。目标不被访问、URL 安全不获保证，Markdown 不生成实时链接。外部正文超链接是有限例外，不表示支持其他外部关系。目标可能含敏感参数，JSON/非 JSON 报告不脱敏。

DOCX `document.numbering` 保留有限编号定义、实例/覆盖、主样式和文档默认声明、直接段落编号及样式引用。null 不代表默认值，numId=0 保留编号抑制声明；不求解继承/有效样式，不生成编号标签。定义、实例、主样式各限 1024 条，保留字符串合计限 1 MiB，层号为 0–8。图片项目符号、自定义/未知编号格式和编号修订超出子集。

<a id="显式-csvtsv--html"></a>

## 四、显式 CSV/TSV → HTML

`convert <input> --format csv|tsv --to html` 使用上述 CSV/TSV 解析边界生成独立 UTF-8 HTML 表格，默认 stdout，可选[受限 Linux/Windows/macOS 实验性原子不覆盖文件保存](atomic-output.md)；不根据探测标签/扩展名选择方言。保留所有已解码单元格字符串及不齐行，不推断表头、不计算公式、不生成链接。输入 4 MiB，输出 HTML 16 MiB，JSON 包装 32 MiB。完整契约见 [HTML 转换](html-conversion.md)。

<a id="显式-xlsx-工作表--csvtsvhtml"></a>

CSV/TSV 另支持显式 `--to csv|tsv` 分隔符转换及同方言规范化，保留解码字符串和不齐行，输出 UTF-8 无 BOM、全字段引用和 CRLF 记录。默认拒绝公式样文本（包括负数文本），显式 preserve 保留原值但有导入执行风险；不静默转数字或加前缀。详见[重新编码契约](delimited-conversion.md)。

## 五、显式 XLSX 工作表 → CSV/TSV/HTML

`convert --format xlsx --sheet <名称>` 或 `--sheet-index <序号>` 必须显式选一张表，配合 `--to csv|tsv|html` 和可选 `--range A1:B2`。与稀疏提取不同，转换生成有界矩形，普通缺失格为空字段；只用存储值/已有公式缓存，缺失缓存拒绝，不执行公式。10000 行、1024 列、100000 格、16 MiB 内容、32 MiB JSON；全工作簿解析预算不变。CSV/TSV 默认拒绝公式式文本，显式 preserve 有导入执行风险，HTML 为转义文本。默认 stdout，可选[受限 Linux/Windows/macOS 实验性原子不覆盖文件保存](atomic-output.md)；详见[XLSX 表格转换](xlsx-table-conversion.md)。

<a id="确定性产物核对不是通用格式验证"></a>

## 六、确定性产物核对（不是通用格式验证）

`verify` 支持 text → HTML/MD、CSV/TSV → CSV/TSV/HTML/MD/XLSX、DOCX → HTML、PPTX → HTML/MD，以及 XLSX → CSV/TSV/HTML/MD，共 19 个源/目标组合。XLSX 必须明确选单表，或仅对 HTML/MD 显式 `--all-sheets`（包含 hidden/veryHidden 和空表）；DOCX 可选图片占位、PPTX 可选源页号。选项适用范围及预算见[完整 CLI 核对契约](architecture.md#十五确定性转换产物核对)。它在内存重新生成预期字节，与同一根目录中的另一已有普通文件逐字节比较；不写文件，也不接纳 `--output-root/--output`。明确的格式、目标、工作表/区域和值策略决定预期字节。相同返回 0，不同返回 6；解析/策略失败单独报告。不扩展自动识别或 Office 支持矩阵，不表示语义、视觉或格式兼容性验证。详细身份、预算与并发修改边界见[核对契约](architecture.md#十五确定性转换产物核对)。

<a id="显式-pptx-本地文本子集提取"></a>

## 七、显式 PPTX 本地文本子集提取

`extract --format pptx` 按 presentation 关系顺序保留幻灯片（含空白/隐藏页），返回局部普通文本和简单矩形表格；形状按 XML 顺序，不是视觉顺序。不合并母版/版式/主题文字，不解析占位符继承、可见性、样式或列表标签，不渲染。局部动态字段、图表/图示、媒体、备注/批注、对象、不受支持的超链接上下文及其他外部关系等整体拒绝。普通局部 run 点击链接可保留不可信惰性目标元数据，不访问/执行目标，text/HTML/MD 仅保留标签；完整结构报告可能暴露目标中的私密信息。支持有限子集不代表完整 PPTX 支持或完整提取。4 MiB 输入、256 页、32 MiB 总解压、16 MiB CLI 输出；详见[PPTX 契约](pptx-extraction.md)。

PPTX 局部图片仅支持包内 image 关系且声明 PNG/JPEG 的引用：picture block 保留未信任名称/title/description 和包内目标，text 使用固定缺失内容标记。声明类型不是图片载荷验证；不解码、导出或 OCR。链接/外部图片和不支持的 MIME/图片扩展整体拒绝，图片元数据总字符串限 1 MiB，并计入形状预算。

DOCX `extract --to text|md` 可输出上述已存储正文的选定表示：raw/JSON stdout 或显式实验性不覆盖文件保存，精确内容摘要随对应报告提供。内容最多 8 MiB、报告最多 16 MiB；不输出结构块/链接目标/编号声明，不生成列表标签，也不是 Word 渲染或通用 Markdown 转换。详见[DOCX 输出合同](docx-extraction.md)。

PPTX `extract --to text` 输出精确的局部存储文本及生成页/图片标记：raw/JSON stdout 或实验性不覆盖文件发布，提供精确 UTF-8 摘要。仅 text（非 md），内容限 8 MiB、报告限 16 MiB；省略结构化 slide/block/picture 元数据，不补全母版文字或图片内容，不代表可见文字/渲染保真。见[PPTX 输出合同](pptx-extraction.md)。

PPTX `--slides 1,3-5` 接受规范的一基页号/闭区间，拒绝重叠、重复、空白、前导零与越界；按源顺序保留原 slide/picture 索引，不补缺口页。完整源解析和预算先执行，最终 JSON 预算才针对筛选结果；未选页错误仍整体失败，不是隐私或访问边界。

<a id="存储文本读取"></a>

## 七之二、非 OOXML 存储文本读取

上表的 `pdf`、`ole2` 三兄弟、`rtf`、`odf`、`epub` 都有对应的显式读取路径，
另有 `document` 命令按探测结果自动路由：

| 命令 | 输入 | 输出 |
| --- | --- | --- |
| `extract --format pdf` | PDF 文本层 | 页级文本、页数、`pdf_type`、`needs_ocr` |
| `extract --format doc\|xls\|ppt` | OLE2 家族 | 正文 / 单元格 / 幻灯片文本 |
| `extract --format odt\|ods\|odp` | OpenDocument | 正文 / 表格 / 幻灯片文本 |
| `extract --format rtf` | RTF | 正文文本 |
| `extract --format epub` | EPUB | 按 spine 顺序的章节文本 |
| `document <input>` | 任意可读格式 | 统一信封，字段对齐下游 `ExtractResult` |

这些路径都**只读存储文本**：不渲染、不 OCR、不访问网络、不调用外部进程。
`extract` 家族额外支持 `--to text` 直接输出原始 UTF-8；`document` 的 `--to` 只接受 `text`。
预算、拒绝规则与逐格式细节见[存储文本读取契约](stored-text-extraction.md)。

## 八、实验性 MCP 暴露范围

可选、默认关闭的 mcp feature 把 fileforge_capabilities、fileforge_inspect、fileforge_plan、fileforge_extract 暴露为四个 stdio 只读工具。MCP inspect 与本表探测范围相同，不验证完整格式；MCP plan 不执行转换，标签不表示支持路线。convert/verify/文件发布/媒体/PDF 渲染均未通过 MCP 暴露；不能把 CLI 能力矩阵直接当成 MCP 工具矩阵。extract 显式支持 text/csv/tsv/xlsx/docx/pptx；Office 每次请求须在打开文件前提供 `accept_stored_content:true`。它返回已存储内容子集，可能包含隐藏表/页、继承隐藏文字、过时缓存与私密链接元数据，不是可见文字、隐私过滤或提示注入净化。仅接受 input、format 和 accept_stored_content，不开放选表/区域/选页、图片/页眉页脚可选模式或目标表示。输入至多 `min(启动 max-bytes, 4 MiB)`，核心解压/结构预算继续生效，序列化报告限 128 KiB，超限不返回部分正文；无硬超时、进程内存限制或 OS 隔离。显式启动 root、协议/并发/会话预算和取消限制见[MCP 契约](mcp-stdio.md)，最终跨平台验收仍待补证。

`convert --format docx --to html` 与同路线 `verify` 已支持：严格正文子集的离线独立 HTML，保留段落与简单表格，源文字全部转义且不生成活动外链/嵌入；不恢复样式、编号或分页，不是 Office 视觉转换。HTML 16 MiB、JSON 32 MiB，仍受 DOCX 共同解析预算限制，详见[DOCX 转换契约](docx-extraction.md#docx--独立离线-html)。

`convert --format pptx --to html [--slides ...]` 与同参数 `verify` 已支持离线文本/简单表格转换：源页序 section、隐藏标记、固定图片缺失占位，不还原视觉；选页之前执行整份解析与预算。详见[PPTX HTML 契约](pptx-extraction.md#pptx--独立离线-html)。

`extract-image` 另支持单张内嵌 PNG 原始字节文件导出，限已接纳的 PPTX 和明确图片索引/目标；受限 PNG 结构及 CRC 检查不代表像素有效、可显示或已安全净化，不自动解码。参见[PNG 导出契约](pptx-extraction.md#单张内嵌-png-原始字节导出)。

同一 `extract-image` 也接受限定 8-bit baseline 单帧单扫描 JPEG；仅标记/表声明检查，不验证熵码或像素，保留 APP/COM 内潜在 EXIF/GPS/缩略图隐私，不应用裁剪/旋转。见[JPEG 子集](pptx-extraction.md#单帧单扫描-baseline-jpeg-原始字节导出)。

DOCX 另有显式 `extract --include-pictures` 正文 inline 图片引用子集与 `extract-image --format docx` 单图原字节导出；默认提取/HTML不扩展，不渲染或解码。见[DOCX 图片契约](docx-extraction.md#显式正文-inline-图片引用与原图导出)。

`convert --format pptx --to md [--slides ...]` 与同参数 `verify` 提供保守 Markdown 内容表示：源页序/隐藏/空白页、围栏段落、转义 GFM 简单表格和固定图片占位。不是视觉还原或提示注入净化；完整解析先于选页。详见[Markdown 契约](pptx-extraction.md#pptx--保守-markdown-文本子集)。

XLSX `convert/verify --to html --all-sheets` 显式将全部表按源序放入一个离线文档，**包括 hidden/veryHidden 与空表**；range 不构成隐私边界。所有表共享矩形格数/输出预算，缓存/格式限制与单表路线一致。详见[全工作簿 HTML](xlsx-table-conversion.md#五显式全工作簿离线-html)。

XLSX 单表也支持 `convert/verify --to md --sheet NAME|--sheet-index N`：生成列头与转义 GFM 单元格，保留所选隐藏表警告，默认公式式文本筛查及显式 preserve；无计算/视觉还原/提示注入净化，另支持显式 all-sheets Markdown。[具体契约](xlsx-table-conversion.md#六选定工作表--保守-markdown)。

CSV/TSV `convert/verify --to md` 提供全文件转义 GFM 表格，生成列头，参差行补空格有损；原 row_widths 仅保留在JSON/文件元数据。默认公式式文本筛查包括负数文本；不计算、渲染或净化提示注入。[Markdown 契约](delimited-conversion.md#csvtsv--保守-markdown)。

XLSX `convert/verify --to md --all-sheets` 按源序包含所有 hidden/veryHidden/空表，统一 range 与值策略；全篇共享矩形/输出/报告预算，失败无部分产物。[全表 Markdown](xlsx-table-conversion.md#七全工作簿--保守-markdown)。

显式 `extract --format text` 完整读取4MiB以内UTF-8子集（最多去一个首BOM，拒绝NUL/指定ASCII控制），非JSON打印ASCII化报告；`convert/verify --format text --to html|md` 提供离线惰性表示及精确核对，不推断编码/执行指令、不保证视觉或提示注入净化。[纯文本契约](plain-text.md)。

## CSV/TSV → XLSX 文本工作簿增量

实际生成固定 Sheet1 的明确 inlineStr 文本格，源字段含负数和公式式拼写均不生成公式；不推断类型、样式或视觉布局。要求显式二进制文件发布，不覆盖，不允许 stdout/JSON 包内容；支持确定性 ZIP 字节 verify。4 MiB 源、100000实际格、每格32767 UTF-16单位、8 MiB全部XML、16 MiB ZIP、1 MiB元数据回执。参差字段、空格/换行和消费者 OOXML 转义边界见[契约](delimited-xlsx.md)；额外强制按当前XLSX读取器4 MiB及XML等预算做内存回读与文本核对，失败无输出；写入器上限并非保证可达，不代表所有Excel版本兼容。

## 局部 UTF-8 窗口读取

`read-text` 提供显式原字节offset/length的局部读取，不是完整格式验证或转换。单次请求4..1 MiB字节，默认64 KiB，最多3字节额外UTF-8边界上下文；整文件size仍≤max-bytes（默认64 MiB，可显式提高）。只在offset0移除一个BOM；下一页使用next_offset。无稳定快照保证，人类报告ASCII转义；详细限制见[窗口契约](text-window.md)。原完整text提取/转换路线4 MiB限制不变。

## 局部 UTF-8 字面搜索

`search-text --literal TEXT` 对指定物理字节范围做有界流式KMP，返回精确偏移而非正文，不提供正则/归一化/全文格式认证。默认扫描4 MiB、硬上限16 MiB、字面≤4096字节、返回≤1000命中，报告≤1 MiB；整个文件仍受max-bytes许可。范围内编码或控制失败无部分命中，结果截断不停止验证。跨页归属、两类续读游标、参数隐私及非快照限制见[契约](text-search.md)。

## DOCX HTML 行内图片兼容增量

`convert/verify --format docx --to html --include-pictures` 显式复用已支持的正文inline图片子集，HTML只保留固定缺图文字标记和周围正文/表格，不包含图片内容或图片引用元数据，不是渲染。默认仍拒图，未知结构/外链/预算失败仍无部分输出；共享原CSP/转义/发布，详细限制见[DOCX契约](docx-extraction.md#html-显式缺图兼容模式)。
