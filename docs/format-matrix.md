# 格式能力矩阵

本页按输入格式列出当前能力；完整命令、路线、构建依赖和示例以[能力总览](capabilities.md)为入口。**PPTX/PPT 整篇或选页导出 PNG/JPG 已支持，走 `render`；Office 导出 PDF 同样走 `render`。** `convert` 仅指存储内容转换，不能用它的目标枚举判断整个项目是否支持图片或 PDF。

## 一、探测结果与读取结果不同

`inspect` 只给前缀或有限 ZIP 元数据证据，不验证正文、像素、CRC、XML 或完整结构；成功并不保证能读取/转换。扩展名不决定类型。

| `inspect` 返回名称 | 依据 | 范围 |
| --- | --- | --- |
| `png` / `jpeg` / `gif` / `webp` | 图片签名 | 不解码像素或确认动画/metadata；已有图片处理另走可选 `image` |
| `pdf` | `%PDF-` 与有限头部版本证据 | 不检查正文、页数或加密；文本层读取和渲染是独立入口 |
| `zip` | 有界 ZIP 目录、本地头及受支持 descriptor | 不解压、验证 CRC 或通用提取 |
| `ooxml_word` / `ooxml_spreadsheet` / `ooxml_presentation` | 必要条目与家族主部件名称 | 家族候选，不是精确 DOCX/XLSX/PPTX 或宏/模板类型认证 |
| `odf` / `epub` | ZIP 中的 ODF/EPUB 标记 | 此处不解析正文或细分 ODT/ODS/ODP |
| `ole2` | CFB 签名 | 此处不读 FIB/BIFF/PPT 记录；具体家族由文档读取器解析 |
| `rtf` | RTF 前缀 | 不进行正文解析 |
| `gzip` | GZIP 签名 | 没有解压、CRC 验证或转换路线 |
| `utf8_text` | 探测片段是受支持的 UTF-8 文本 | 不是全文编码认证，不区分 CSV/Markdown/HTML/JSON/源码 |
| `unknown` | 无专用匹配或空文件 | 可继续尝试显式、已知格式读取；不保证成功 |

`legacy_word` / `legacy_spreadsheet` / `legacy_presentation` 属于旧 Office 读取器产生的具体家族证据，不能当成 `inspect` 已完成 CFB 内容解析。UTF-8 前缀可能在 8192 字节边界切开字符而返回 unknown。未知 ZIP 派生格式仍可能只标记 zip。[探测合同](container-inspection.md) · [PDF 头部证据](pdf-inspection.md)

<a id="显式-csvtsv-表格提取"></a>
<a id="显式-xlsx-子集提取"></a>
<a id="显式-docx-正文子集提取"></a>
<a id="显式-pptx-本地文本子集提取"></a>
<a id="存储文本读取"></a>

<a id="一显式-csvtsv-表格提取"></a>
<a id="二显式-xlsx-子集提取"></a>
<a id="三显式-docx-正文子集提取"></a>
<a id="七显式-pptx-本地文本子集提取"></a>
<a id="七之二非-ooxml-存储文本读取"></a>
<a id="局部-utf-8-窗口读取"></a>
<a id="局部-utf-8-字面搜索"></a>

## 二、按输入格式选择功能

表中“原生内容转换”表示 `convert`，与视觉排版分开；“外部路线”表示 CLI 已实现编排，仍须配置对应引擎。所有“支持”均受具体格式子集与预算约束。

| 输入 | 原生读取/解析 | 原生内容转换 | 外部路线 |
| --- | --- | --- | --- |
| UTF-8 / Markdown 等文本 | `document` / `extract --format text`；局部 `read-text` / `search-text` | text → HTML/MD | `reformat` 的 TXT/MD → DOCX/HTML，可继续将 DOCX 交给 render；没有直接浏览器排版 |
| CSV / TSV | 显式字符串行列，可选编码/分隔符 | CSV/TSV → CSV/TSV/HTML/MD/XLSX | 没有直接 CSV/TSV 渲染路线，可先生成 XLSX 再 render |
| DOCX | 正文、简单表格、有限编号/链接、标题和区块窗口。`--json document --docx-body` 可绑定源摘要并通过 [`--revision-view`](docx-extraction.md#选择正文修订视图) 读取段内简单插入或删除。`extract` 可显式选择页眉页脚、inline 图片、合并几何模式 | DOCX → HTML 可显式保留[表格合并跨度](docx-extraction.md#html-显式合并单元格子集)；`extract --to text\|md` 可另输出正文 | WordCraft/LibreOffice → PNG/JPG/PDF；Pandoc → MD/TXT/HTML |
| DOC | 旧 Word 主正文 | 无 convert 路线 | WordCraft/LibreOffice → PNG/JPG/PDF；LibreOffice → DOCX |
| PPTX | `office-inventory` 查顺序和隐藏页。正文支持幻灯片文字、表格、图片引用及源页筛选。`pptx-notes` 单读演讲者备注，`document --include-speaker-notes --slides` 可选页合读正文和备注。兼容模式报告未引用备注的省略 | PPTX → HTML/MD；`extract --to text`；`pptx-slice` 发布可编辑选页 | DeckCraft/LibreOffice → PNG/JPG/PDF，默认全篇 |
| PPT | 旧 PowerPoint 幻灯片文字 | 无 convert 路线 | LibreOffice → PNG/JPG/PDF 或 PPTX |
| XLSX | `office-inventory` 查表名和可见性，加 `--include-defined-names` 读取定义名称。正文支持稀疏格、存储值/公式缓存、合并/有限数字格式声明及选表/选区。`extract --name` 选本地静态定义名称，可加 `--cell-pages` 一次返回连续多页 | 单表 → CSV/TSV/HTML/MD；所有表 → HTML/MD | LibreOffice → PNG/JPG/PDF，支持可见表/A1 打印区 |
| XLS | BIFF8 存储单元格及已有公式缓存，`xls-dates` 另读支持的内置日期格式 | 无 convert 路线 | LibreOffice → PNG/JPG/PDF 或 XLSX |
| PDF | `document-info` 查验证页数，可选抽样。正文支持 JSON 选页、逐页部分返回、框线表和有限单行填色表 | `pdf-tables-xlsx` 导出识别出的表及合并格；`extract --to text\|md` 输出正文 | Poppler 或可选进程内 Hayro → PNG/JPG，qpdf 和 `pdfinfo` → 选页 PDF。Pandoc 可经文本桥接 → DOCX，无版式恢复 |
| ODT / ODS / ODP | 存储正文/单元格/幻灯片 | 无 convert 路线 | LibreOffice → PNG/JPG/PDF |
| RTF | 正文与常见 CJK 代码页 | 无 convert 路线 | LibreOffice → PNG/JPG/PDF 或 DOCX |
| 微信桌面聊天导出 ZIP | 显式 `wechat-export` 读取三种已知 TXT 文件名，支持 UTF-8 和 GB18030 | 无 convert 路线 | 只读 JSON，媒体载荷不解析。见[聊天导出合同](wechat-export.md) |
| EPUB | 按 OPF spine 顺序的正文 | 无 convert 路线 | 没有已接入渲染/reformat 路线 |
| PNG / JPEG / WebP | 可选 `image info`、`image pixel-diff`、`image dominant-colors`、`image measure-crop`；`inspect` 只探测 | 使用独立 `image transcode`，不走 convert | 原生图片模块，不需要 Office 引擎；图像测量限每源 4,194,304 像素，native WebP 是独立 feature |
| GIF / BMP | 可选 `image pixel-diff`、`image dominant-colors`、`image measure-crop`。GIF 用逻辑画布首帧并返回帧回执，`inspect` 可探测 GIF 签名 | 无 | 有界像素测量，热图及裁剪发布 PNG |
| ZIP / GZIP | 有限容器或签名探测 | 无 | 无通用解包、压缩或格式转换 |

存储内容读取不需要外部进程或网络。`document` 自动按内容路由，`extract` 显式指定格式。CSV/TSV 的行列不能由统一 document 自动推断。

默认 `reformat` 提供 Markdown、DOCX、HTML、RTF 和 TXT 的显式互转、Markdown AST 导出及文本型 PDF → DOCX，具体组合见[能力表](capabilities.md#可编辑文档转换)。

| 可选组件 | 对应格式 |
| --- | --- |
| `word-render-native` | 0.0.5 宿主 `full` 启用。DOC/DOCX → PDF、PNG、JPG，DOC → DOCX，DOCX → DOC/HTML |
| `pptx-render-native` | PPTX 打印、整篇或选页 PNG/JPG。原生 DeckCraft 返回导出页的 `font_check`，仅检查部分文字所请求的字体族 |
| `html-word-native` | 静态 UTF-8 HTML → 可编辑 DOCX 或二进制 DOC |
| Linux x2t 外部运行时 | DOC/PPT/XLS → 对应 OOXML |

[桌面组件、输入子集和安装边界](desktop-office-runtime.md)

[纯文本](plain-text.md) · [CSV/TSV](delimited-extraction.md) · [DOCX](docx-extraction.md) · [PPTX](pptx-extraction.md) · [XLSX](xlsx-extraction.md) · [PDF/旧 Office/ODF/RTF/EPUB](stored-text-extraction.md)

<a id="显式-csvtsv--html"></a>
<a id="显式-xlsx-工作表--csvtsvhtml"></a>

<a id="四显式-csvtsv--html"></a>
<a id="五显式-xlsx-工作表--csvtsvhtml"></a>
<a id="csvtsv--xlsx-文本工作簿增量"></a>
<a id="docx-html-行内图片兼容增量"></a>

## 三、内容转换、页图与可编辑格式

精确的 19 个原生转换组合、render 后端矩阵和 15 条 reformat 路线集中在[能力总览](capabilities.md)，并由测试与能力报告逐项对照。XLSX 转换必须选单表或显式 HTML/MD `--all-sheets`；CSV/TSV → XLSX 必须输出文件。

文档 → PNG/JPG/PDF 走 render，支持整篇、多页及 PNG/JPG 选页；PDF 目标始终整篇。PPTX 的 `--slides` 仅用于存储内容，render 的 `--pages` 指导出 PDF 页码，不是同一类选择。XLSX 渲染以打印页为单位，不以单元格或表索引替代页码。

单份 PDF 的 `render --backend hayro` 默认按物理尺寸限制放大倍数。OCR 可用 `--pdf-box-units` 按页框坐标缩放，用 `--max-source-pages` 限制选页前的原始页数。选页、像素和字节限制仍生效。

LibreOffice 页图默认经过 Poppler，带 `pdf-render-native` 的构建支持显式 `--rasterizer hayro`。输入和页码仍按 LibreOffice 的排版 PDF。

macOS 上的 LibreOffice 演示渲染默认给微软雅黑增加本机黑体回退。多核 macOS 的 Poppler 多页 PNG 可并行处理并按源页序交付。Hayro 在同一文档内有限复用渲染缓存。字体选择与调度策略见[视觉导出合同](integration-contract.md#二页图与-pdf-渲染)。

XLS、XLSX、ODS 的 LibreOffice 路线可用 `--whole-sheet` 把每张表排成单页，再输出 PDF 或页图。该模式包括隐藏表，且忽略原打印区域。

页图可调最长边、JPEG 质量、单份文档累计像素和产物字节。Office 整篇 PDF 支持产物字节限制。批量 PDF 页图逐份应用相同的设置，默认用 Poppler，`pdf-render-native` 构建可选 `batch-render --backend hayro`。

[内容转换](xlsx-table-conversion.md) · [视觉导出与依赖](integration-contract.md#二页图与-pdf-渲染) · [可编辑文档转换](integration-contract.md#office-格式转换)

<a id="确定性产物核对不是通用格式验证"></a>

<a id="六确定性产物核对不是通用格式验证"></a>

## 四、确定性产物核对（不是通用格式验证）

`verify` 覆盖已声明的 19 个 convert 源/目标组合，使用相同选表/范围/页筛选/值策略再生成，并与已有产物逐字节比较；不写文件。不能用它比较任意 PDF/Office 的视觉或语义等价，也不验证 render/reformat 的保真度。[核对合同](architecture.md#十五确定性转换产物核对)

## 八、实验性 MCP 暴露范围

可选 mcp feature 暴露十个只读工具。`fileforge_document_info` 查 PDF 页数和可选样本。`fileforge_extract` 支持 text/CSV/TSV/XLSX/DOCX/PPTX，`fileforge_document` 还支持 PDF/旧 Office/ODF/RTF/EPUB。Office 存储内容须按请求声明接受该语义，报告上限 128 KiB。MCP convert/plan/verify 仅 text/CSV/TSV 的 10 条路线。 [MCP 合同](mcp-stdio.md)

## 预算、保真与已知缺口

OOXML CLI 默认 lossy、库 Policy 默认 strict：strict 输入 4 MiB、单部件 8 MiB、总解压 32 MiB；lossy 分别为 64/32/128 MiB，仍受 `--max-bytes` 与 XML/文本/结构预算约束。兼容处理逐项写入 losses，表示转换保留 `lossy_partial_content`。CSV/TSV/普通文本输入仍为 4 MiB。其他模块有各自独立预算，不能把一个命令的上限当成全项目上限。[兼容策略](ooxml-compatibility.md)

DOCX 兼容模式省略已知的节内页码编排属性 `w:pgNumType`，并随正文报告损失。页码字段和含内容的结构仍按各自的正文子集处理。

原始内嵌图片导出与页面渲染分开；图片模式见[图片指南](../skills/fileforge/references/images.md)。加密/DRM、OCR、公式复算、XLS 日期显示、PDF 表格/版式恢复、任意 Office 编辑、完整外部进程隔离等缺口见[已知限制](known-gaps.md)。能力与验收证据也不同：本机 macOS 的通过记录不等于所有平台和引擎通过。[当前实测](quality-validation-20261110.md)
