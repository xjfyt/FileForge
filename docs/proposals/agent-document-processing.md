# FileForge 面向 MiWork Agent 的文档处理实施计划

计划基线为 2026-11-13 的 FileForge 当前工作树（HEAD `44816db`，含 PDF 表格和 Markdown 工作区增量）及 MiWork `c2001c8c`。首个交付目标是让 Agent 先低成本了解文件，再读取有用的页、章节或工作表，最后只对需要视觉处理的部分生成图片或调用 OCR。后续将 MiWork 已有的本地处理能力按路线迁入 FileForge，通过兼容适配逐步替换。

## 本轮实施与验证

- **已落地的 PDF 工作流。** FileForge 提供页树计数和显式抽样、按页正文、长 PDF 选页图、选页子集 PDF、框线表工作簿及引擎预检。MiWork 在配置本地 worker 后可通过 `pdf_read` 查页数及选读原页。`file_convert` 的选页和宿主图片 OCR 可继续按页组合。
- **真实 PDF 验收。** `test_data` 的 12 份 PDF 共 75 页，页数与独立 Poppler 一致，全部可导出首页图和单页 PDF。7 份三页以上的文档截取首尾页，子集再渲染所得 14 张 PNG 与原文件对应页字节一致。3 份 PDF 生成 26 张工作表，9 份明确报告无支持的框线表。通过独立 ZIP/Excel 读取核对结构、合并和文本类型。
- **选页 OCR 烟测。** 对一份 8 页扫描件，仅生成第 1 页图，本地 Windows OCR 仅执行一次并返回文字。真实样本原件 SHA-256 保持一致。线上 OCR、模型调用及最终 MiWork 发行包不在该烟测范围内。
- **已落地的 Office 和批量入口。** 6 份 DOCX 验证标题目录、源哈希绑定的区块续读和生产者缓存页数。4 份 PPTX 的 50 张幻灯片以及 4 份有效 XLSX 的工作表目录与独立 ZIP/XML 检查一致，另 1 份 `.xlsx` 因容器签名不符被拒绝。PPTX 目录查询的实际读入量约为这批源文件大小的 3.6%，小型 XLSX 的元信息重复读取可能超过源大小。`xls-dates` 另读有限的 BIFF8 内置日期。`batch-document` 在 66 份真实文件中读取成功 64 份，明确排除 1 份临时文件和 1 份不支持的容器。`batch-render` 成功生成 8 份 PDF 的选页图。源文件 SHA-256 均保持一致。

后续仍需补齐 Word 物理分页的缓存与自动复用、PDF 版面阅读、通用批量转换与实时进度、知识工作台同句柄接入和逐路线生产迁移。当前调用方法见[能力总览](../capabilities.md)。下文的现状表保留实施前基线，便于核对改变。

源版本校验已接到 PDF 元信息、逐页正文、选页渲染和裁页。FileForge CLI 可让四条路线复用同一源 SHA-256。MCP 支持元信息与逐页正文绑定。MiWork 还可把同一摘要传给本机选页出图。真实样本的 12 份 PDF 均通过同一摘要的元信息、首页文字和页图核对，错误摘要全部拒绝，源文件摘要保持一致。 [版本绑定合同](../integration-contract.md)

## 现状与首要缺口

| Agent 任务 | 已有能力 | 需要补齐 |
| --- | --- | --- |
| 先看 PDF 有多少页 | FileForge `inspect` 返回头部证据。`document` 或 PDF `extract` 返回总页数，同时做正文工作。MiWork 已有 `pdf_read(mode=probe)`，输入上限 128 MiB，返回页数及抽样分类，无正文。底层分类后的检查可能继续访问未抽样页。 | FileForge 提供独立的页树元信息模式，允许完全跳过页面内容解码。按需抽样，明确返回抽样页号和覆盖范围。 |
| 只读 PDF 的几页 | FileForge CLI `document --json --pages` 和 `extract --format pdf --json --pages` 已支持。只解码选中页的内容流，仍加载有界输入、处理交叉引用和检查整棵页树。CLI 可显式保留部分结果。只读 MCP 的 `fileforge_document` 已接受 `pages`。 | MiWork `pdf_read` 的正文模式接入选页和部分结果。把当前只裁剪返回正文的预算延伸到处理和报告两层，给可续读的定位。 |
| 取出扫描页或图表页 | `render --pages … --to png` 或 `jpg` 已可导出选页并返回原页号、尺寸和哈希。MiWork `file_convert` 有选页及 `renderedPageMap`，可接已有图片 OCR。FileForge `render` 对源 PDF 总页数有 256 页限制，先检查总页数再执行选页。 | 解耦来源总页数与产物页数预算，让长 PDF 的单页出图可用。另提供选页 PDF 产物。图片页、嵌入原图、单页 PDF 各有独立语义。 |
| 先看 Word 的内容和页数 | DOC/DOCX 有存储正文读取。DOCX 有正文块、显式分页符和有限结构。当前 `document.pages` 只用于 PDF。Word 物理页来自布局引擎。 | 默认先给可定位的标题、段落、表格及逻辑区块。存储页数提示单独标为缓存。明确需要“第 N 页”时，用一次 Office → PDF 的快照获得引擎实际分页。 |
| 先看演示和工作簿结构 | PPTX 已支持 `--slides`，XLSX 已支持精确选表和 A1 范围，两者当前选择前仍做完整解析。MiWork 的工作簿查询另有查找、表格对象和分页等合同。 | 先做目录级元信息，再按幻灯片、工作表或区域读取。后续优化未选部件的解码开销，保留包准入和预算检查。 |

现有行为与限制见[能力总览](../capabilities.md)、[格式矩阵](../format-matrix.md)、[PDF 选页契约](../stored-text-extraction.md#pdf-逐页部分读取)、[MCP 合同](../mcp-stdio.md)和[渲染契约](../integration-contract.md)。MiWork [历史覆盖对照](../miwork-coverage.md)以旧提交为基线，实施前按本计划所列当前调用链刷新。

## 阶段 0 固定合同和评测基线

1. 记录两仓库提交、工作区增量、二进制 feature、引擎版本与平台。固定同一份测试样本的哈希与预期结果。覆盖长 PDF、纯扫描、混合文本和扫描、空白页、损坏单页、错误页树、图表有文字的页面、DOCX 字体替换分页、隐藏幻灯片和多表工作簿。
2. 为每类任务记录冷启动及热缓存耗时、峰值内存、读取字节、实际解码和渲染的页数、JSON 字节数、Agent 可见文字量以及 OCR 调用的页数。页数、来源页号、文字顺序、图像质量和产物哈希各有独立验收。
3. 固定 MiWork 老调用的兼容样本，包括缺省正文、`mode=probe`、报告裁剪、`fileVersion`、转换页号映射和知识工作台证据。128 MiB 的 MiWork PDF probe 覆盖与 FileForge 当前 64 MiB 正文上限需显式协商，迁移前保留现有覆盖。

交付是样本清单、预期结果和对照指标。先记录实际基线，再确定耗时和内存阈值。功能验收从首轮开始要求元信息路径零页面内容解码、选页读取只解码目标正文、OCR 只消费明确选中的页。

已复现的基线包括 257 页合成 PDF 的第 257 页可读文字，但单页渲染被 256 页源文档限制拒绝。另用一份约 3 MiB 的 8 页扫描 PDF 验证，选读第 1 页时仍读入整个输入，结果返回总页数 8、`pages_selected=[1]`、`pages_needing_ocr=[1]`，此时全局 `needs_ocr=false`、`pdf_type=undetermined`。这两项结果应进入首期回归。MiWork 的 `miwork-doc-extract` 库测试为 73 通过、1 跳过，跳过项是 1 GiB 流式烟测。MiWork 的 PDF probe 拒绝路径、选页产物登记和 PDF 页图针对性测试通过，浏览器排版测试因缺托管依赖跳过。

MiWork probe 的 `sampledPageCount` 计的是初步分类采样。当前锁定的 `pdf-inspector 1.19.0` 会对部分分类做补扫或检查未采样页的字体。首期验收应直接记录解码器访问的页面和内容流，用长文档、未选大内容流及未选损坏页验证实际工作量。

另对一份 27 页文本 PDF 用现有 release 二进制测量，预热后各运行五次取中位数。`document --no-sections` 选第 1 页约 8.2 ms、3.7 kB JSON，整篇约 15.2 ms、62.3 kB JSON。该样本展示了响应和 Agent 上下文的节省。文件读入与正文解码未在这次计时中分项测量。 [已有真实 PDF 评测](../pdf-benchmark-20261112.md)

## 阶段 1 PDF 先查页数再按页读

### 1.1 提供轻量元信息

- 在 `fileforge-core` 提取 PDF 结构入口，复用现有有界交叉引用与页树验证。遍历真实页树确认 `page_count`，可按请求返回部分页面的尺寸、旋转和原始页码。元信息路径跳过正文、图片和表格解码，也无需调用外部引擎。第一版可继续读取有界文件缓冲，并报告实际读取成本。按需 I/O 留给基线证明全量缓冲成为瓶颈之后。
- 建议增设 `document-info` CLI 及等价只读 MCP 工具。默认只返回基础元信息与覆盖范围，目录、页标签、字段元数据按需且有长度预算。额外的有界样本模式接收明确选页，或采用可预测的少量采样策略，返回 `sampled_pages`、逐页信号和 `coverage=sample_only`。样本信号只适用于已检查页。
- 加密、结构损坏、超限、结构无法确认分别返回稳定诊断。若未来接纳修复路径，显式标记来源与置信状态。页数缓存或 PDF `/Count` 声明以各自来源报告。

建议报告包含 `format`、`size_bytes`、`unit_kind`、`selection_capabilities`、可选来源版本及现有诊断。页数使用带来源的 `pagination`，`basis` 区分 `verified_page_tree`、`cached_producer` 和 `rendered_pdf`，未知时允许空值。页树模式标记文字状态为 `not_checked`。Word 逻辑区块、PPTX 幻灯片和工作表范围分别使用对应的定位单位。

### 1.2 对 Agent 暴露选页、预算和继续读取

- MiWork 保留 `pdf_read(mode=probe)` 和无新参数的 `text` 行为。增加可选 `pages`，按 1 基物理页索引接受编号和闭区间。新增入口沿用 FileForge 的选页校验，错误范围或不适用路线明确拒绝，禁止静默扩大到整篇。MiWork 已发布的 `file_convert(indexes)` 继续在适配层按原合同升序去重。MCP 增补显式部分页能力，选页、部分失败和读取报告预算沿用同一核心逻辑。
- 返回总页数、已请求页、已检查页及页级状态。区分有可读文字、已检查但无可读文字、正文解码失败，以及尚未检查。可补独立图像或版面证据。合法空白页和待 OCR 页在有证据时分别归类，证据不足时保留未知状态。带少量文字的图表页仍可由用户指定走视觉处理。
- 新模式采用有界页批次和输出字节预算。大页按可定位的文字块返回，或提供显式超限诊断和后续读取入口。续读位置、输出模式和来源版本一起校验。文本报告按需选择逐页或合并正文，避免向 Agent 重复返回两份文字。保留已有 `warnings`、`losses`、`diagnostics`、`notices` 与 CLI 部分结果语义。
- 暂不预设持久缓存。若同文档多次选页的交叉引用成本确实占主导，在单次 worker/宿主会话内复用已验证的文档索引，按来源版本和策略隔离，限制内存、TTL 和并发。用已有可信来源版本或打开对象绑定续读。完整 SHA-256 可选，用于需要内容绑定的操作。

建议的新 CLI 调用形态如下。最后一条已存在，直接用于第一轮集成测试。

```text
fileforge --root <input-root> --json document-info contract.pdf
fileforge --root <input-root> --json document-info contract.pdf --sample-pages 1,173
fileforge --root <input-root> --json document contract.pdf --pages 170-175 --allow-partial-pdf-pages
```

验收用 MiWork 现有 221 页长 PDF 用例和 FileForge 新的 300 页及更长合成 PDF。选中第 1、12、300 页时总页数保持准确，原页号映射一致。未选内容流故障不影响被选页读取，结构级故障独立失败。用有文字、纯图、空白、密集中文和损坏混合样本验证逐页状态、续读进展、来源变化拒绝和 MCP 128 KiB 报告上限。验证 MiWork 原 probe 与无选页 text 的结果兼容。

## 阶段 2 选页产物与 OCR 接线

1. **先复用现有页图。** 拆开 PDF 源结构预算、选中页数、单页像素、累计像素和产物字节。优先处理 257 页以上 PDF 的单页导图，保留整篇导出限额。MiWork 第一版沿用现有 `file_convert` 选页和图片 OCR 路由，FileForge 逐步承接页图。评测 MiWork 已用的 Hayro 与 FileForge 已用的 Poppler，检查中文、CJK 字体缺失、旋转、裁剪框、透明图层、表单和大图。 [Hayro 上游](https://github.com/LaurenzV/hayro)
2. **增加选页 PDF。** 建议独立的 `pdf-slice` 路线，输出一个子集 PDF，清单同时记录输出页序和来源页序。候选先用独立工具做兼容性对照，再决定受控外部后端或 Rust 库。检查裁剪框、旋转、字体资源、表单、注释、标签、书签、附件、链接与签名状态。选页裁剪与对外披露分别定义合同。需把子集交给其他服务时，MiWork 按来源权限和已验证的产物范围决定是否允许。 [qpdf 页选择合同](https://qpdf.readthedocs.io/en/stable/cli.html#page-selection)
3. **按页执行 OCR 并合并。** MiWork 依据用户指定、已检查的无文字页或视觉需求生成页选择，只把需要处理的页图交给已有 OCR 端口。保存来源版本、原始页码、生成引擎、OCR 提供方和失败页。保留原有文本层，OCR 结果以独立来源记录，同页有冲突时供调用方判断。知识工作台原有需要整篇覆盖的入口继续按其完整性规则运行，选页结果可作为局部证据。
4. **上线受控执行。** 文本查询保留只读 MCP。产物写入先通过 MiWork 现有授权、隔离目录和登记机制调 FileForge。超时、取消、资源上限和临时目录清理按运行边界验收。

验收场景为一份 300 页合同，第 173 页是扫描页。Agent 先取得总页数，指定区间读出文字和第 173 页状态，只生成第 173 页图并发起一次 OCR。返回记录仍指向第 173 页。另验子集 PDF 的页序、资源和内容，异常结束无成功回执，转换前后原件哈希一致。权限未授权时，OCR 上传调用次数为零。

## 阶段 3 按 Office 文档结构低成本读取

| 顺序 | 工作项 | 验收 |
| --- | --- | --- |
| 3.1 Word 结构目录 | 从 DOCX 标题样式、显式大纲级别、段落、表格和分节信息生成有界目录及稳定块定位。支持按标题、块范围和字节预算读取。`docProps/app.xml` 的页数若可取得，返回缓存来源及未知新鲜度。旧 DOC 先承接可稳定取得的正文和分段。 | 有无缓存、缓存过期、显式分页、自然换页、连续分节和不同字体样本都可区分。修改文档后，旧位置必须重新定位。 |
| 3.2 Word 实际分页 | MiWork 在明确请求物理页时选定已配置后端，生成并复用同一布局 PDF，沿阶段 1–2 读取、出图、切页。以输入版本、引擎版本、字体环境和参数标识布局，避免前后两次排版页码漂移。 | 页数、文字、预览和子集都来自同一布局快照。换引擎、字体或原件时生成新快照。Word 物理页结果明确标明后端。 |
| 3.3 PPTX 与工作簿目录 | PPTX 返回幻灯片数、隐藏状态、可选标题。区分演示原始幻灯片序与导出 PDF 页序。XLSX 返回工作表名称、顺序、可见性、已声明与实际检查的范围，按需接入表、定义名称和查询游标。CSV/TSV 提供可显式指定方言的抽样及窗口。 | 隐藏页、同名线索、空表、稀疏大范围、公式无缓存和超大工作簿均有明确状态。按指定部件读取后维持源序，范围选择的 I/O 节省单独量化。 |
| 3.4 补办公正文缺口 | 优先 XLS 数字格式与 1900/1904 日期、DOCX 标题继承/列表/脚注/图片定位、PPTX 备注和占位符继承。数据分别保留原值、显示值、缓存值与公式文本。按 MiWork 的真实失败样本再排 OFD 数电票、宏/模板 OOXML、XLSB 及常见 ODF/RTF/EPUB 缺口。 | 使用独立 Office 产物与授权样本核对日期、中文、公式缓存、标题、备注与页码。各格式分别申明可读结构及损失，未解析内容有明确报告。 |

MiWork `doc_read(mode=outline/locate)` 的编辑 `fileVersion` 继续由宿主签发。FileForge 的块或页定位用于读取和证据映射，接入编辑需另行验证原件版本和写入权限。 [DOCX 提取](../docx-extraction.md) · [PPTX 提取](../pptx-extraction.md) · [XLSX 提取](../xlsx-extraction.md)

## 阶段 4 借鉴 Filee 补齐转换工作流

### 官方便携版实测

在 Windows 临时目录运行官方 `v2.4.0` x64 便携版 CLI。归档 SHA-256 与发布校验和匹配，`filee-cli.exe` 的 Authenticode 状态为 `Valid`。测试使用合成样本，原件哈希前后相同。源码调研基线 `1c7ea5fd` 晚于该发行版。 [Filee v2.4.0 官方发行](https://github.com/KnifeLemon/Filee/releases/tag/v2.4.0)

| 实测项目 | 结果与实施取舍 |
| --- | --- |
| 引擎和路线发现 | `formats doc --json` 将本机可用目标与安装引擎后可用目标分开。`engines --json` 区分未安装与系统发现。FileForge 可进一步分别报告实际安装版本和可下载版本。 |
| 选页图片、子集 PDF 和拆页 | 三页 PDF 选第 2、3 页时生成两张页图、一个两页子集 PDF，拆页预设则生成两个单页 PDF。用独立 `pdfinfo` 核验子集页数。 |
| 选页负例 | 同一 PDF 选第 4 页出图仍成功并导出三页。TXT、Markdown 和 XLSX 实测也存在接受 `--pages` 却输出所选范围外内容的情况。FileForge 应按路线声明选页能力，并用越界、不适用和包含敏感非选页内容的合成样本做反向验收。 |
| 可编辑表格和 Word | 带 2 × 2 框线表的 PDF 可生成 XLSX，`00123` 保持文本，`12.50` 写成数值并带格式。无可用表时明确报错且无产物。PDF → DOCX 样本包含可编辑表，另一个无文字的页面以图片保留。 |
| 生成器互操作 | Filee 用 PDFsharp 生成的单页图片 PDF 可由 Poppler 计页及渲染，但 FileForge 读正文时报 `Corrupt Flate stream in PDF`。将这类内容流损坏、页树可读的样本纳入元信息回归，单独保留正文解码错误。 |
| 批量失败处理 | 两个有效 PNG 和一个损坏 PNG 一起转 WebP，最终逐项报告两成功一失败，进度事件由 stderr 单独提供。 |

### 实施优先级

| 优先级 | 交付 | 实施与验收 |
| --- | --- | --- |
| P1，可与阶段 1 并行 | **本机引擎预检** | 复用已有 `render` / `reformat` 路线矩阵和 Demo 的发现逻辑。区分编译支持、本机依赖可用、输入准入与实际执行。报告候选、路径、检测版本、可安装包版本、依赖缺口和原因。显式选择的引擎优先，策略由调用方控制。验证缺依赖、版本不符、路径含空格和非 ASCII、探测超时、PPTX 有多种后端、Office → PDF 只用到所需验证器。 |
| P1，可与阶段 2 并行 | **框线 PDF → XLSX** | 复用现有 PDF 框线结果和 XLSX 写入能力。每个表输出一张工作表，保留合并关系和可追溯的原始页号。首版写显式文本单元格，回执说明命中与未能检查的页。验证前导零、超长编号、公式式文本、跨格、无可用表、部分失败与预算超限。跨页合并和数字/日期推断待有标注样本后作为显式选项。 |
| P2 | **批量读取和转换** | 从显式输入清单起步，复用单文件入口。保留顺序、逐项结果与幂等发布语义，按后端并发控制，支持取消。JSON 最终回执与进度事件分开。覆盖一坏多好、命名冲突、队列取消、超时和重试，产物与来源一一对应。 |
| P2 | **面向阅读的 PDF 版面模式** | 在现有字面分页 Markdown 之外增加显式版面模式，逐步恢复分栏阅读顺序、标题、段落及图表位置。先验中文双栏、跨栏标题和无边框表候选，再决定是否输出更丰富的可编辑 DOCX。发布指标需包含顺序正确率、表格精度、资源成本和内容损失。 |
| P3 | **拓展本地转换与发布** | 按 MiWork 生产使用量与失败样本选择旧 Office 升级、MD/HTML 浏览器排版和更多办公输入。先做共享路线发现和清单，再视使用情况评估引擎版本固定、离线包、哈希校验和暂存安装。使用当前独立分发与第三方许可流程。 |

Filee 的任务队列、同源的界面与 CLI 路线判断，以及分平台可选引擎管理可作为实现参考。多跳路线逐条审核中间表示的损失和资源成本，按 MiWork 的业务需求选择组合。 [Filee 架构](https://github.com/KnifeLemon/Filee/blob/1c7ea5fd/docs/ARCHITECTURE.md) · [Filee 引擎](https://github.com/KnifeLemon/Filee/blob/1c7ea5fd/docs/ENGINES.md) · [FileForge 分发说明](../license-packaging.md)

## MiWork 接入顺序与回退

| 接入面 | 首次切换 | 验收后扩大 |
| --- | --- | --- |
| `pdf_read` / `doc_read` | MiWork 在现有工具名下调用 FileForge 新的有界读取合同。先给新请求使用元信息和选页，保留既有兼容行为。 | 用按格式、操作和平台的开关扩大覆盖。只对明确可回退的实现能力缺口保留旧本地路线，权限拒绝和预算拒绝沿原分类返回。 |
| `file_convert` / `ocr` | MiWork 先承接选页请求与产物登记。按本地路线逐项替换 PDF 页图、Office 渲染和旧 Office 重排。 | 迁移到共享后端后比较来源页号、产物质量、取消和错误语义。远程转换、OCR 选择与上传授权由 MiWork 保持现有产品行为。 |
| `read_file` / `web_fetch` / 知识工作台 | 保留各入口的输入准入及输出语义。`read_file` 的普通文本行号沿用原语义。知识工作台已有 `Read + Seek` 的有界原件 profile 和已准入句柄，可优先复用到 FileForge 核心。 | 以文件版本、抽取器版本、参数及覆盖范围标记缓存和证据。局部读取和部分失败独立记账，现有需要全文的索引保持完整性要求。 |

保留 `miwork-doc-extract` 作为兼容门面。现有按路径工作的 Agent 工具可用固定版本 CLI/JSON 先做对照接入。知识工作台应通过 FileForge 的 Rust reader 或有界字节接口处理已经准入的原件，沿用同一打开句柄和变更复核。外部引擎继续在有超时和取消的受控进程中执行。FileForge 提供文件级事实、结构、转换及产物合同。MiWork 负责用户授权、路径和来源准入、租户和市场策略、云服务、文档编辑令牌、产物登记和知识证据。

迁移每条路线时做旧实现和新实现的本地同样本对照。核对稳定错误码、页序、字段含义、文本语义、耗时和资源。明确切换条件与回退开关。用于知识抽取时，给新引擎单独的缓存身份，避免混入已有缓存和引用。

桌面发布沿用 MiWork 已支持的目标系统和宿主安装方式。每个平台独立验证原生依赖、字体和引擎探测、进程终止及产物回执。MCP 保持为其他 Agent 的可选接入方式，MiWork 可通过现有工具直接获得新增能力。

MiWork 当前核查入口为 `crates/miwork-product-shell/src/office_toolkit/tools.rs` 的 `pdf_read`、`crates/miwork-doc-extract/src/pdf_probe.rs` 的 PDF 抽样、`crates/miwork-doc-extract/src/profile.rs` 的原件 profile、`crates/miwork-product-shell/src/office_toolkit/engines/pages.rs` 的 PDF 栅格、`crates/miwork-product-shell/src/office_toolkit/file_convert.rs` 的页映射与登记，以及 `crates/miwork-product-shell/src/knowledge_workspace/source_readers.rs` 的原件句柄复核。

## 实施检查点

1. **首个合并单元**交付 PDF 元信息 core、CLI、能力报告及测试。确认元信息路径能给 Agent 总页数，且零正文解码。
2. **首个 MiWork 验收单元**贯通 `pdf_read` 元信息、指定范围、逐页状态和选择性 OCR，覆盖长 PDF 单页栅格限制。引擎探测可并行交付。
3. **首个 Office 验收单元**贯通 DOCX 目录、区块续读和按需物理分页快照，再推进 PPTX/XLSX 目录与查询。框线 PDF → XLSX 可独立验收。
4. **每个能力变更**同步 `capabilities`、总览、格式矩阵、MiWork 覆盖、集成契约及 FileForge 技能，执行默认和全功能 `capability_docs`、相关格式测试以及 `python scripts/check_docs.py`。涉及引擎、写入或分发时，另记录真实目标平台和产物验收。 [测试指南](../testing.md)

首批工作可分为 PDF 元信息与选页契约、长 PDF 页图与 MiWork 按页 OCR、引擎预检三个并行任务。MiWork 的选页读取接线依赖首个合同稳定，OCR 可先用现有 Hayro 页图路线验证。选页 PDF、PDF → XLSX 及 Word 布局复用可分别交付，均有独立回归，局部故障可按路线回退。
