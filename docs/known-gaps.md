# 未完成事项与已知限制

这份文档记录 FileForge 的设计边界与已知缺口。

- **设计边界**：各入口的职责和使用条件。
- **已知缺口**：应该做、现在还没做，写明触发条件、当前表现和建议方案。

## 一、设计边界

| 边界 | 现状 | 原因 |
| --- | --- | --- |
| 视觉导出走独立入口 | `render` 显式调用外部引擎生成 PDF 或 PNG，仅适用于受信输入 | 文本读取与视觉布局有独立的能力和验收条件。见[渲染接入](integration-contract.md#二页图与-pdf-渲染) |
| OCR 与模型由宿主负责 | 文本层读取报告 `pages_needing_ocr` | FileForge 负责确定性的本地文件处理 |
| 不解密 | `/Encrypt`、FIB 加密位、ODF `encryption-data`、EPUB 正文加密一律拒绝 | 不猜密码、不做暴力尝试、不内置密钥 |
| 本地处理 | FileForge 不提供云转换或云 OCR，`render` 外部引擎的网络权限由运行环境控制 | 宿主决定其云端与进程策略 |
| 文本解析在进程内完成 | `document`、`extract` 等存储内容读取入口使用 Rust 核心 | `render` 的外部进程由调用方显式配置 |
| 文本读取与转换分开 | `document` 只读文本，`--to` 只接受 `text` | PDF 和 DOCX 的 Markdown 表示走 `extract --to md`；转换路线另查 `capabilities` |

## 二、已知缺口

### 1. PDF：逐页部分读取的适用范围

默认仍按整篇严格读取。传 `--json --allow-partial-pdf-pages` 可保留可读页并返回失败页原始页码、诊断和退出码 5。传 `--json --pages 1,3-5` 可减少内容流解码和返回量。每次选页仍检查整个文件的交叉引用和页树。交叉引用修复回退、文档级预算拒绝及所有请求页无法解码均不能产生部分结果。 [PDF 读取契约](stored-text-extraction.md#pdf-逐页部分读取)

### 2. PDF：无框线、开放网格和扫描表格

普通正文提取不推断行列。显式 `--pdf-tables` 支持页面内容流的闭合框线网格及矩形跨格；
它不恢复无边框表、跨页表关系或图像中的表格。对此类输入需要更强的版面/OCR 引擎和独立验收。
[PDF 读取契约](stored-text-extraction.md#pdf-markdown-与框线表格)

### 3. PDF：不支持加密与签名验证

`/Encrypt` 直接拒绝（包括仅设置权限密码、内容本可读的情况）；不验证数字签名，也不读取
签名字典。需要「只读内容、忽略权限位」时必须换实现（涉及 RC4/AES 与标准安全处理器）。

### 4. XLS：日期显示为序列号

默认正文仍保留底层数值。显式 `xls-dates` 可读取 BIFF8 日期系统和少量明确的内置日期格式，返回原始序列号、单元格坐标及可表示的 ISO 日期。自定义、区域相关和纯时间格式仍待支持。 [旧 Office 读取合同](stored-text-extraction.md#四旧版-officeole2--cfb)

### 5. XLS：消费生产者保存的公式结果

已恢复 FORMULA 后的字符串和跨记录长缓存，按工作表归属输出。缺少缓存时留空，损坏缓存拒绝。公式计算和缓存新鲜度由办公引擎负责。

### 6. XLS：只支持 BIFF8

BIFF5/BIFF7（Excel 5.0/95）以 `unsupported_legacy` 拒绝。这类文件仍在老系统里出现，
但结构差异大（无 SST、字符串内联），需要独立解析路径。

### 7. DOC：只读主文档文本流

**触发**：页眉页脚、脚注尾注、文本框、批注。

**当前表现**：这些位于 `ccpText` 之外的 CP 区间，被有意跳过（`ccpFtn`/`ccpHdd`/`ccpTxbx`）。
表格会退化成制表符分隔的文本流，没有行列结构；域只保留结果文字，不保留域代码。

**建议方案**：按 FIB 里的 `ccp*` 分区读出各区间并分别标注来源（例如 `section: "Header"`）。
需要额外处理「同一 CP 区间被多个故事复用」的情况。

### 8. RTF：未知代码页沿用回退

已支持显式声明的 GBK、GB18030、Big5 等常见代码页。缺少或使用未知 `\ansicpg` 的文件仍沿用 UTF-8/Windows-1252 回退。 [支持的代码页](stored-text-extraction.md#六rtf)

### 9. ODF：列表符号和格式化显示值

ODF 列表按存储段落读取，生成的序号和符号依赖列表样式。ODS 缺少显示文本时已读取有类型的存储值。显示格式和公式计算仍依赖办公引擎。

### 10. 三份 XLSX 样本使用未知容器

**触发**：`test_data/报销/` 下 3 个 `.xlsx`，前四字节分别为 `89 7D 1C D3`、
`89 7D 1C DC` 和 `89 7D 1C 35`。

**当前表现**：`unsupported_document`（退出码 3）。三份文件的格式和保护状态均未确认。

标准加密 OOXML 使用 CFB 容器中的 `EncryptionInfo` 和 `EncryptedPackage` 流，这三份样本缺少
CFB 文件头。新增识别规则需要原始生成器或容器格式的可复现证据。 [Microsoft 格式规范](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-offcrypto/b60c8b35-2db2-4409-8710-59d88a793f83) · [英国国家档案馆格式登记](https://pronom.nationalarchives.gov.uk/fmt/494)

### 11. 大文档的全文与章节预算

`document` 默认返回全文和章节。传 `--no-sections` 可缩小报告。XLSX 制表符展开已在生成前检查 8 MiB 文本预算。超大文档的逐页或分段读取仍待完成。

### 12. 文档级并发与批量路由

`batch` 保留多文件探测。`batch-document` 提供有界批量正文读取，`batch-render` 支持多份 PDF 的选页出图。混合格式批量转换、运行中取消和实时进度仍由调用方编排。 [批量合同](integration-contract.md)

### 13. MCP 文档报告预算

`fileforge_document` 提供统一读取，默认省略章节，报告上限 128 KiB。大 PDF 可以先用 `fileforge_document_info` 查页数，再缩小正文请求范围。超出预算可用 CLI 获取更大的报告。 [MCP 合同](mcp-stdio.md)

### 14. CSV/TSV 仍需要显式方言

`document` 不把 `.csv` 拆成列：`inspect` 只把它识别为文本，行结构需要
`extract --format csv|tsv`，可按来源显式设置编码与分隔符。结构查询、坏行报告与游标等高级读表语义仍由上层负责。 [CSV/TSV 读取契约](delimited-extraction.md)

### 15. 可信输入渲染仍需要外部引擎

`render` 支持配置 WordCraft、DeckCraft、LibreOffice 或 Poppler。Office 页图基于引擎导出的 PDF，
页数和版式受导出设置、字体与引擎版本影响。Windows 使用 Job 管理引擎进程树，Unix 在成功、失败、超时及监控异常后终止同组进程。调用方负责确认输入可信、配置外部引擎权限及登记产物。文件系统、网络和硬资源限额需要宿主隔离。 [渲染接入](integration-contract.md#二页图与-pdf-渲染) · [跨平台验收](platform-local-validation.md)

2026-11-10 macOS 实测发现本地运行时 LibreOffice 默认输出存在中文方框。现已在 FileForge 本体增加系统字体配置：未指定 `FONTCONFIG_FILE` 时使用本机字体，已有配置原样保留。字体改变会影响 Word / Excel 分页；部署环境仍必须固定字体并检查实际页图，不能仅以退出 0 或图片解码成功判定视觉通过。 [历史基线](macos-validation-20261110.md#五中文渲染的环境问题与复测) · [本轮修复与验证](quality-validation-20261110.md)

### 16. Unix 分离进程与宿主强制终止

成功和非零退出后遗留普通组内后代的问题已修复，并覆盖成功、失败、超时三种回归。当前报告 `unix_process_group_on_exit`。
主动 `setsid` 脱离进程组的后代仍不受原组信号约束；FileForge 被 `SIGKILL` 时无法执行收尾，可能留下后代和 scratch 目录。这两类场景需要宿主进程监督与工作目录回收，不能把进程组清理解释为完整沙箱。 [历史观察](macos-validation-20261110.md#六unix-进程生命周期实测缺口)

## 三、优先级建议

1. **Unix 宿主监督**（16）。对分离后代和父进程死亡提供宿主回收与工作目录清理。
2. **Word/PPT 视觉回归**（15）。已有 Windows 真文件和 4:3、隐藏页合成测试，以及 macOS LibreOffice / Poppler 实机记录。下一步固定引擎和字体，对照 Office 导出核验分页与图表，并补齐 Linux 的真实后端测试。
3. **XLS 日期显示**（4）。补齐日期格式和 1900/1904 日期系统的解释。
4. **PDF 大文档重复读取**（1）。调用方可用页范围限制解码和返回量。跨请求复用交叉引用和页树需要先定义文档版本及缓存生命周期。
5. **MiWork 仍需宿主提供的路线**。保留版式的 PDF → DOCX、浏览器排版、云 OCR、权限和知识库写入。 [逐项覆盖](miwork-coverage.md)

## 四、这些结论的证据

- 逐个执行 `document` 读取 `test_data` 的 138 个文件，133 成功，3 个容器未识别，2 个临时文件被排除。该结果只验证存储文本读取。
- BIFF8 字符串缓存用 LibreOffice 生成的双工作表和 5,000 字符结果回归。真实 XLS 也通过文本读取和渲染。
- 存储文本读取的其他单测及拒绝路径见[测试证据](stored-text-extraction.md#九测试证据)。
- 2026-11-10 macOS arm64 原生读取、转换、字体及进程生命周期复跑见[完整记录](macos-validation-20261110.md)，138 个原始文件的路径、大小与 SHA-256 前后相同。
