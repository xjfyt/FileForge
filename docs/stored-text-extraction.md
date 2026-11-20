# 存储文本读取契约（PDF / 旧版 Office / ODF / RTF / EPUB）

本文覆盖 FileForge 除 OOXML 之外的全部**存储文本**读取路径，以及把这些路径统一起来的
`document` 命令。它们共同回答同一个问题：**生产者在文件里存了什么文字，按阅读顺序是什么？**
它们都不回答另一个问题：**这份文档看起来是什么样。**

## 一、共同边界（先读这一段）

| 会做 | 不会做 |
| --- | --- |
| 读取已存储的字符/单元格/幻灯片文本 | 渲染页面、生成图片或 PDF |
| 按文档内声明的顺序输出（页序、表序、页序/spine 序） | 还原版式、字体、颜色、分栏、分页 |
| 报告结构性问题与预算拒绝 | 猜测缺失内容、补全继承样式 |
| 纯本地解析，零网络、零外部进程 | 调用云端 OCR、云转换或任何外部引擎 |
| 遇到加密文档明确拒绝 | 尝试解密 |

存储文本读取报告 `pages_needing_ocr`，全篇没有文本层时另标记 `needs_ocr=true`。
文字识别由宿主决定。 [宿主边界](integration-contract.md#模型与线上服务边界)

这张表描述存储文本读取。视觉导出使用独立的 `render` 命令。PDF 部分成功和 XLS 日期格式等缺口另有记录。 [渲染接入](integration-contract.md#二页图与-pdf-渲染) · [已知限制](known-gaps.md)

## 二、`document` 统一入口

```bash
fileforge --root <root> document <input> [--to text]
fileforge --root <root> --json document <input> [--no-sections]
fileforge --root <root> --json document scan.pdf --allow-partial-pdf-pages
```

流程是「探测 → 路由 → 统一信封」：

1. `inspect` 先给出容器级别的结论（前缀签名 + 有界 ZIP 目录 / OLE2 目录）；
2. 按结论分派给拥有该格式的读取器；
3. 组装 `DocumentText` 信封。

信封字段与下游 `ExtractResult` 习惯一致：

| 字段 | 含义 |
| --- | --- |
| `format` | 实际读取到的家族：`docx`/`xlsx`/`pptx`/`pdf`/`doc`/`xls`/`ppt`/`odt`/`ods`/`odp`/`rtf`/`epub`/`text` |
| `source` | 文本来源路径，见下表；**没有 OCR / 云端取值** |
| `text` / `text_chars` | 全文与字符数（`chars()`，不是字节） |
| `sections` | PDF 一页一项、XLSX 一表一项、PPTX 一页一项、EPUB 一章一项。传 `--no-sections` 时为空数组 |
| `pages` | **仅 PDF**，页数 |
| `needs_ocr` | **仅 PDF**，是否全篇无文本层 |
| `pdf_type` | **仅 PDF**，`text_based` / `scanned` / `mixed` |
| `pages_needing_ocr` | **仅 PDF**，一基页码升序 |
| `pages_undecodable` / `page_diagnostics` | 部分 PDF 报告中的失败页原始序号、错误码和说明 |
| `engine` / `fidelity` | 实际执行的引擎与保真声明 |
| `input.detected_format` | 探测能证明的容器（`odf`/`ole2`/`ooxml_word`/…），与 `format` 不同是正常的 |
| `diagnostics` / `warnings` / `losses` / `notices` | 失败原因、实际风险、逐项解析损失与常规能力说明 |
| `exit_code` | 与 CLI 退出码一致 |

`source` 取值：

| `source` | 适用格式 |
| --- | --- |
| `pdf_text_layer` | PDF |
| `stored_body_text` | DOCX |
| `stored_cell_values` | XLSX |
| `stored_slide_text` | PPTX |
| `stored_legacy_text` | DOC / XLS / PPT（OLE2） |
| `stored_odf_text` | ODT / ODS / ODP |
| `stored_rtf_text` | RTF |
| `stored_epub_text` | EPUB |
| `decoded_utf8_text` | 纯 UTF-8 文本 / Markdown |

`--to md` 不是读取目标（exit 2）：指定源格式时，PDF 和 DOCX 可使用独立的 `extract --to md` 表示。
`--to text` 默认输出裸文本，与 `--json` 一起使用时返回报告。XLSX 的制表符展开限制为 8 MiB，超限可用 `extract --format xlsx` 按表或范围读取稀疏单元格。

退出码沿用全局含义：`1` 是 I/O 失败（路径不存在、权限），`2` 是输入结构损坏，`3` 是
「识别了但不支持 / 已加密」，`4` 是预算或安全检查拒绝，`5` 是显式启用的 PDF 部分结果。`document` **保留探测阶段的
退出码**：文件不存在就是 `1` + `status: failed`，不会因为「读不出正文」被改写成 `3` +
`unsupported`，否则调用方会把路径错误当成格式不支持而跳过重试。

<a id="pdf-文本层"></a>

## 三、PDF 文本层

### 查询页数与按需抽样

```sh
fileforge --root /input --json document-info book.pdf
fileforge --root /input --json document-info book.pdf --sample-pages 1,3-5
fileforge --root /input --json document-info book.pdf --sha256
```

`document_info.pagination.count` 来自验证过的页树，`basis=verified_page_tree`。默认 `coverage=metadata_only`，跳过页面内容流，仍在输入预算内加载文件并验证交叉引用和页树。CLI 默认 64 MiB，可用 `--max-bytes` 调整至 128 MiB。抽样显式选择最多八页，`coverage=sample_only`，仅报告样本页状态、待 OCR 候选和诊断。样本页的局部解码失败可返回 `partial` 和退出码 5。无可读文字的页可能是空白或矢量，交给宿主决定后续处理。

纯 Rust 实现，无外部渲染器、无 `pdfium`/`mupdf`/`poppler` 依赖。

- **对象与交叉引用**：经典 xref 表、xref 流（`/Type/XRef`）、`/Prev` 链、`/ObjStm` 对象流；
  xref 损坏时回退到全文件对象扫描（`reconstructed_xref=true`）。`/Prev` 从**当前 trailer** 读取，
  所以增量更新（签署、另存、追加编辑）的多段 xref 会被完整串联，后一段的同号对象覆盖前一段。
  修复扫描只做**一次**并按「最后出现的定义为准」建表：增量更新是追加而不是原地改写，
  后出现的同号对象才是当前版本；匹配要求两侧都有分隔符，`112 0 obj` 不会被当成对象 12。
- **过滤器**：`FlateDecode`（含 PNG predictor 1–15）、`LZWDecode`（`/EarlyChange` 默认 1）、
  `RunLengthDecode`、`ASCIIHexDecode`、`ASCII85Decode`。`DCTDecode`/`JPXDecode`/`CCITTFaxDecode`
  只出现在图像 XObject 上，而文本路径从不解码图像；若**内容流**声明了不支持的过滤器，
  默认以 `unsupported_pdf` 整体拒绝。显式部分读取可报告这种单页故障。
- **字体与编码**：`ToUnicode` CMap（`codespacerange`/`bfchar`/`bfrange`）、Type0/CID 的
  `/W`、`/DW` 宽度表、`FontDescriptor`/`MissingWidth`、WinAnsi 回退。同一文档内有界复用成功解码的间接字体（最多 64 个字体、65,536 个映射与宽度项）；默认正文仍保持原有顺序。
- **排版判定**：内容流算子 `BT/ET/Tf/TL/Td/TD/T*/Tm/Tj/'/"/TJ/BI`；用未缩放的文本空间笔位
  与行矩阵判断词间空格与换行，`TJ` 位移 `< -200` 视为空格。
- **空格策略**：几何间隙先挂起（`pending_space`），在下一个字符到来时才决定是否落成空格；
  两侧都是 CJK 时该间隙视为字距而非词界，不插空格。这一条直接影响中文 PDF 的可读性
  （否则会得到 `检 测 维 度`）。
- **分类**：`text_based`（全部页有文本）、`scanned`（全部页无文本）、`mixed`。
  `needs_ocr` 只标记全篇无文本层，混合 PDF 按 `pages_needing_ocr` 选页。
- **拒绝**：`/Encrypt` 一律拒绝（`encrypted_pdf`），不求凭据、不尝试解密。

### PDF Markdown 与框线表格

```sh
fileforge --root /input extract book.pdf --format pdf --to md
fileforge --root /input --json extract book.pdf --format pdf --to md --pages 3,5-7
fileforge --root /input --json extract book.pdf --format pdf --pdf-tables --pages 5-7
fileforge --root /input --json pdf-tables-xlsx book.pdf --pages 5-7 --output-root /out --output tables.xlsx
```

- `--to md` 生成 `## Page N` 源页号标题，并把提取到的文字放在 Markdown 围栏里。围栏长度超过源文字中的反引号串；控制字符（LF/TAB 除外）用 `\u{0000}` 这样的字面量表示。成功检查但没有文字的页保留标题和 OCR 提示；失败页看 JSON 的 `pages_undecodable`。原始文本不变。无 JSON 时 stdout 仅输出 Markdown，stderr 写警告和产物 SHA-256；JSON 保留提取报告，附加 `output_format=markdown`、`markdown`、`output_sha256`。PDF 提取不接受 `--output-root/--output`。
- `--pdf-tables` 只在请求时执行，要求 PDF 的完整 JSON 表示（不能组合 `--to`），可以组合选页和部分读取。它从页面内容流中的轴对齐描边或窄填充矩形恢复闭合网格。未检出描边网格的页可识别由紧邻、等高且各自填色的矩形组成的单行表，至少两个格须含已存储文字。两种方式均按位置分配文字。表在同一页内按从上到下、从左到右返回。每项有 `page`、`rows`、`columns`、`cells[]`；页号、行、列均从 1 开始；跨格只返回锚点、`row_span`、`column_span` 和文本。单元格保留内部换行，跨页表不会自动拼接。
- JSON 的 `document.tables: []` 表示没找到符合子集的网格，不能证明没有表格。无边框、开放网格、倾斜文字、图片、表单 XObject 和复杂裁剪不在保证范围内；也不会把数值猜成数值类型。每页最多采集 1024 条线和 16,384 个文本片段，单个网格最多 4096 个基本格；全篇另有几何工作预算和 65,536 单元格 / 8 MiB 的表格正文预算。几何超限的页不返回表格，但保留正文并在 `table_pages_limited` 报告；超出文档表格输出上限整体拒绝。扫描页仍由 `pages_needing_ocr` 标识。

`pdf-tables-xlsx` 使用同一表格识别器，每表一张工作表，最多 32 张。保留文本、合并几何和回执中的源页映射，省略表外正文、样式和布局。文本值保持为显式字符串，便于保留前导零与长编号。没有可用表、选页无效或正文解码失败时不发布工作簿。已有文件不会被覆盖，回执和持久性语义见[原子发布](atomic-output.md)。

### PDF 逐页部分读取

`--json document INPUT --pages 1,3-5` 与 `--json extract INPUT --format pdf --pages 1,3-5` 按原始页码选择正文。页码从 1 开始，接受单页和闭区间，拒绝重复、重叠、逆序及越界。回执按文档页序返回 `pages_selected`，并保留原始总页数。选择子集时，`pdf_type=undetermined`，宿主应以 `pages_needing_ocr` 逐页判断。单次只需合并正文时，`document --no-sections` 会省略逐页文本副本。

只需逐页正文时，用 `document --json --sections-only`，可同时传 `--pages` 和 `--allow-partial-pdf-pages`。回执标明 `text_representation=sections_only`，逐页文字只出现在 `sections`，`text` 为空，`text_chars` 是逐页字符数之和。此模式限 PDF，与 `--no-sections` 和 `--to` 冲突。

已用 `document-info --sha256` 记录源版本时，将返回的 `input.sha256` 作为 `--expect-sha256` 传给 `document --json --sections-only`。它校验实际用于解析的字节，匹配时在读回执中报告同一摘要。 [跨调用校验合同](integration-contract.md)

选页仍读取受限原始文件并验证交叉引用和完整页树，跳过未选页的内容流解码。它可以与部分模式组合，此时退出 5 只反映本次选中页里的解码失败。显式选齐所有页时可返回整篇文本层分类。

`--json document INPUT --allow-partial-pdf-pages` 和 `--json extract INPUT --format pdf --allow-partial-pdf-pages` 可以保留已读页。只在交叉引用与页树可核对时恢复单页失败。成功检查的无文字页仍列入 `pages_needing_ocr`，损坏页列入 `pages_undecodable` 并附逐页诊断。部分报告为 `status=partial`、退出 5、`pdf_type=undetermined`，原始总页数和页码保留。

部分模式只恢复已定位到页面的内容流、字体或局部结构错误。交叉引用修复、混合 `/XRefStm`、缺失对象、加密、页树错误、所有页解码失败和文档级预算拒绝都会整体失败。默认读取仍保留既有的交叉引用修复路径。

预算：输入 64 MiB、单流 32 MiB、累计解码 128 MiB、5000 页、20 万对象、嵌套 32 层、
内容算子 500 万、输出 800 万字符、JSON 32 MiB。

## 四、旧版 Office（OLE2 / CFB）

`fileforge --root /input --json xls-dates legacy.xls` 返回 BIFF8 的 `xls_dates`。读取工作簿 1900 或 1904 日期系统与单元格 `XF` 的内置数字格式 ID 14、15、16、17、22。结果保留一基行列、原始序列号及来源（存储数值或公式缓存）。可表示日期给出 ISO 值，Excel 的虚构 1900-02-29 等值保留序列号及原因。自定义、区域相关和纯时间格式留给后续支持，默认正文仍返回原始数值。

- **容器**：512 字节头 + `D0 CF 11 E0 A1 B1 1A E1` 签名，FAT/DIFAT、mini FAT 与 mini stream
  （cutoff 4096）、目录扇区 128 字节条目、大小写不敏感流查找、链环检测。
  末扇区未按扇区边界填充时按零补齐，声明为 mini 流但 mini stream 不可用时回退到常规链。
- **家族判定**：只看目录里的顶层流，不看扩展名——`WordDocument` → DOC、
  `Workbook`/`Book` → XLS、`PowerPoint Document` → PPT。
- **DOC**：FIB 魔术 `0xA5EC`、`fEncrypted`（拒绝）、`fWhichTblStm` 选 0Table/1Table、
  Clx → Pcdt → PlcPcd 片段表，PCD 的压缩位（CP1252）与 UTF-16LE 分支；Word 控制字符归一化
  （`\r` → 换行、`\x07` → 制表、域标记丢弃）。
- **XLS**：BIFF8 记录流，`BOF` 版本校验、`FILEPASS` 加密拒绝、`BOUNDSHEET` 表名、
  `SST` + `CONTINUE` 跨行分段（每段重启 option byte）、`LABELSST`/`LABEL`/`NUMBER`/`RK`/`MULRK`/
  `FORMULA` 缓存值，包括随后的 `STRING` 与跨记录缓存。按 `BOUNDSHEET` 偏移分配到对应工作表。RK 三种编码（整数、IEEE 高 32 位、除 100）全部解码。
- **PPT**：`recVer|recType|recLen` 记录树，仅 `recVer & 0xF == 0xF` 视为容器；
  **只收集 Slide 容器内的文本原子**，且要求文本原子紧跟其 `TextHeaderAtom`。
  母版（`1016`）、备注（`1008`）与大纲列表（`4080`）会被跳过：它们在幻灯片之前出现，
  收录会把母版占位文字算到第一页头上。幻灯片文本的 `\r`（段落）与 `\v`（软换行）归一化为换行。

## 五、OpenDocument（ODT / ODS / ODP）

- 包：ZIP + `mimetype`（首个条目、stored）+ `content.xml` + `META-INF/manifest.xml`。
- 家族判定先看 `office:body` 的子元素（`office:text` / `office:spreadsheet` /
  `office:presentation`），再看 `mimetype`——**内容优先于声明**。
- ODT：`text:h`/`text:p` 为段落，`text:span`/`text:a` 内联并入，`text:s`（按 `text:c` 展开空格）、
  `text:tab`、`text:line-break` 有明确字符含义，表格按行输出为制表符分隔。
- ODS：每张 `table:table` 一个 section。有效行列重复数按原声明展开，内部空列保留，连续空行按正文归一化合并。零、负数和非数字声明拒绝。缺少显示文本时读取有类型的存储值。
- ODF 统一在生成前检查累计展开字符预算。ZIP 条目继续校验，正文提取只保留内容、类型及清单数据。 [OASIS 重复属性规范](https://docs.oasis-open.org/office/OpenDocument/v1.3/os/part3-schema/OpenDocument-v1.3-os-part3-schema.pdf) · [合成回归](local-robustness.md)
- ODP：每个 `draw:page` 一个 section，`text:p` 逐段输出；`notes`（备注页）不计入幻灯片正文。
- 批注（`office:annotation`）与修订记录（`text:tracked-changes`）**不进正文**。
- `META-INF/manifest.xml` 含 `encryption-data` 时拒绝（`encrypted_document`）。

## 六、RTF

- 组栈 + 控制字状态机；`\*` 与已知「不承载正文」的目的地（字体表、颜色表、样式表、
  文档信息、图片、对象、页眉页脚、脚注、域指令 `\fldinst`、书签、列表定义等）整组跳过。
- `\field` 本身**不跳过**：`{\*\fldinst ...}` 被跳过，`{\fldrslt 文本}` 保留，所以超链接显示文字留下、
  URL 指令不留。
- `\uN`（含负值回绕到 UTF-16 区）按 `\ucN` 丢弃后续替代字符；跨两个转义的 UTF-16 代理对
  （BMP 外字符，如 emoji）会合并成一个字符，落单的半个代理输出 U+FFFD 而不是被静默丢弃；
  原始字节与 `\'hh` 转义合成字节串后，按组内已声明的 `\ansicpg` 解码。支持 932、936、949、950、1250 至 1258、54936、65001。
  没有受支持的声明时保留原有 UTF-8 和 Windows-1252 回退。
- `\par`/`\line`/`\sect`/`\page`/`\row` 为换行，`\tab`/`\cell` 为制表符，
  `\emdash`/`\endash`/`\bullet`/引号类为符号字符；`\bin` 跳过其后 N 字节原始数据。
- 括号不平衡直接拒绝（`invalid_rtf`），不做容错补齐。

## 七、EPUB

- 包：ZIP，`META-INF/container.xml` → `rootfile@full-path` → OPF。
- 从 OPF `manifest` 建立 `id → href/media-type`，再按 `spine` 的 `itemref` 顺序读取，
  **阅读顺序由出版方声明决定，不是 ZIP 条目顺序**；spine 为空时退回按条目名排序的
  `*.xhtml|*.html|*.htm`。
- href 相对 OPF 目录解析，`%XX` 解码，`#fragment`/`?query` 丢弃；
  超出包根（`..` 越界）的引用直接丢弃，不做钳制。
- 正文提取按块级元素分段（`p`/`div`/`h1..h6`/`li`/`tr`/…），`br` 换行，`td`/`th` 制表，
  `script`/`style`/`head`/`title` 一律不计入正文。
- `META-INF/encryption.xml` 里点名了**正文文档**时拒绝（`encrypted_document`）；
  只点名字体（EPUB 字体混淆）时照常读正文——混淆不影响文字，拒绝反而是误报。
- 实体：XML 五个预定义实体 + 常见 HTML 命名实体 + 数字/十六进制引用；
  未知命名实体丢弃而不是原样输出。

## 八、诊断码

| 码 | exit | 含义 |
| --- | --- | --- |
| `invalid_pdf` | 2 | PDF 结构不可解析 |
| `unsupported_pdf` | 3 | PDF 结构超出子集（如不支持的对象/过滤器形态） |
| `encrypted_pdf` | 3 | 存在 `/Encrypt`，拒绝解密 |
| `invalid_legacy` | 2 | OLE2/BIFF8/PPT 记录结构损坏 |
| `unsupported_legacy` | 3 | OLE2 中无 Word/Excel/PowerPoint 流，或无存储正文 |
| `encrypted_document` | 3 | Word FIB 加密位或 ODF `encryption-data` |
| `invalid_odf` | 2 | 不是可读 ZIP、缺 `content.xml`、XML 损坏 |
| `unsupported_odf` | 3 | `office:body` 不是 text/spreadsheet/presentation，或无正文 |
| `invalid_rtf` | 2 | 非 RTF 头、十六进制转义截断、括号不平衡 |
| `unsupported_rtf` | 3 | 无存储正文 |
| `invalid_epub` | 2 | 缺 `META-INF/container.xml`、缺 rootfile、XML 损坏 |
| `unsupported_epub` | 3 | spine 与回退都没有可读文档，或无正文 |
| `security_rejected` | 4 | 超出字节/字符/节点预算 |
| `transient_file_excluded` | 3 | `~$`、`.~`、系统元数据等临时/锁文件被自动排除 |

### PPTX 正文与演讲者备注

默认 `document` 读取幻灯片正文。显式使用 `--json document --include-speaker-notes INPUT`，按原始顺序合读已存正文及活动备注，并返回备注来源、总页数与完整 ZIP 的 SHA-256。可用 `--slides 1,3-5` 指定范围，用 `--no-sections` 省略重复正文。见[备注合同](pptx-extraction.md#演讲者备注)。

## 九、测试证据

- 单元测试（core，共 354 项）：CFB 3、PDF 文本层 16（含 xref `/Prev` 串联、对象号边界、
  增量更新、LZW 位宽增长往返、RunLength、空串不吞空格）、旧版 Office 10、XML 宽松读取 6、
  ODF 9、RTF 10（含代理对合并）、EPUB 11（含加密拒绝与字体混淆放行）。
- 端到端：`crates/fileforge-cli/tests/document.rs` 用 `tests/fixtures/markup/` 下由
  `generate.py` 生成的 ODT/ODS/ODP/RTF/EPUB 真实包体，验证读取结果、信封字段、
  拒绝路径与临时文件排除。
- 真实语料：逐个执行 `document` 读取 `test_data` 的 138 个文件，133 成功，3 个 XLSX 的容器未识别，
  2 个临时文件被自动排除。
  其中 83 个 PDF 全部解析成功，2 个扫描件正确标记 `needs_ocr`；4 个旧版 Office 文件
  （2 doc / 1 xls / 1 ppt）全部读出正文。
