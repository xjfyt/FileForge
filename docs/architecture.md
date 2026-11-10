# 架构与报告契约

<a id="当前结构"></a>

## 一、当前结构

当前能力与命令入口统一见[能力总览](capabilities.md)。

图示导航：[当前软件架构](01-visual-atlas.md#三当前软件架构)与[表格转换和字节核对](01-visual-atlas.md#四表格转换与字节核对)。图示是概念概览，本页与功能合同仍是具体行为的事实源。

```text
crates/fileforge-cli   clap、命令分发、报告与产物发布、render/reformat 外部进程编排
        |
crates/fileforge-core 路径策略、探测、文档/表格存储读取与转换、原图导出、文本窗口/搜索、核对、可选图片处理
        |
crates/fileforge-mcp  可选只读 stdio 适配（从 CLI 启动，复用 core）

demo/                 独立 Streamlit 体验界面，调用 CLI；不属于 Rust 库接口
```

`fileforge-core` 不依赖 CLI，进程内存储内容路径不访问网络或启动 Office 引擎。CLI 的 `render` / `reformat` 显式启动配置的外部程序，只接受受信输入；这不提供 OS 沙箱或断网保证。默认 Rust CLI 没有 GUI、网络监听 API、插件加载器或持久化任务队列。可选 MCP 为 stdio；独立 Demo 有仅监听本机的 Web 界面。不能把 core 的本地只读边界概括为“整个项目没有外部转换进程”。

<a id="单文件探测流程"></a>

## 二、单文件探测流程

1. `Policy::new` 建立根目录策略。Unix 规范化根目录并持有目录描述符；Windows 将相对根目录与当前目录组合，从盘符锚点逐组件打开并持有目录句柄，不先跟随 junction 做 canonicalize。
2. 将输入转换为根目录内的相对路径。拒绝 `..`、不支持的路径前缀和空路径；绝对输入必须与策略中解析后的根目录词法前缀匹配。
3. Unix 使用 `openat` 逐组件打开，并设置 `O_NOFOLLOW`；中间组件要求为目录，最终对象要求为普通文件。Windows 使用单组件、句柄相对的 `NtCreateFile` 打开并检查 reparse 属性及对象类型。非 Unix/非 Windows 平台关闭探测能力并返回安全拒绝。
4. 读取文件元数据，以 `max_bytes` 检查大小。默认 64 MiB。该上限是输入大小准入条件，不是实际读取量。
5. 先读取最多 `min(8192, max_bytes)` 字节，进行前缀判断。非 ZIP 到此为止；ZIP 在同一已打开文件上 seek，受限读取尾部、中央目录、本地头和标准非 ZIP64 12/16 字节 data descriptor，不解压载荷；CRC 字段一致性检查不是实际载荷 CRC 验证。
6. 返回报告。非 ZIP 成功附带 `not_validated`；ZIP 成功附带 `payloads_not_validated`，表示仅完成有限元数据检查。ZIP 检查拒绝时为 `failed/security_rejected/4`，不会回退成成功的普通 ZIP。详见[容器检查](container-inspection.md)。

Unix 根目录本身在 `canonicalize` 阶段可以解析符号链接；输入路径组件不允许符号链接。根目录必须由可信调用方选定并保护，不能把这个策略视作通用文件系统沙箱。文件内容的并发改写不受阻止。

<a id="windows-路径约束与验证状态"></a>

### 1、Windows 路径约束与验证状态

- 只支持盘符根目录语法，例如 `C:\data`，也接受盘符的 verbatim 形式；拒绝 UNC、设备命名空间、drive-relative 路径和根目录中的 `..`。
- 驱动器锚点后的根目录与输入组件逐一打开；拒绝所有已检查对象的 reparse point，包括符号链接、junction 及带 reparse 属性的云占位对象，不只拒绝指向根外的链接；根目录自身及盘符锚点下各祖先也受检查。拒绝 ADS（冒号）、设备保留名和尾部空格/点等模糊组件。
- `FILE_TYPE_DISK` 与盘符语法不证明存储位于本机。映射网络驱动器没有被排除，网络后端的语义与可靠性尚未验证；不能宣称“仅本地磁盘”。
- **优先使用相对输入路径。** 绝对输入按路径组件做词法前缀匹配，而非根据最终文件身份或 Windows 常见大小写别名匹配。解析后根目录为 `C:\data` 时，不能假定 `\\?\C:\data\file` 或大小写不同的根前缀可被接受；使用绝对路径时保持根前缀的拼写和前缀形式一致。
- 句柄固定已打开对象，不能阻止内容改写、硬链接或目录重命名，也不能替代 OS 沙箱。

Windows 能力查询已将 `inspection_available` 和 `security.handle_relative_no_follow` 设为 true；`descriptor_relative_no_follow` 仍为 Unix 专用字段。这些字段描述已编译实现，不代表原生测试已经通过。

Windows 原生作业已在 [c31e4d1 CI](https://github.com/xjfyt/FileForge/actions/runs/41779028928) 通过。该证据仅对应这一提交/运行环境；交叉编译或静态审查本身不等于其他版本的 Windows 实机测试通过。

CLI `plan` 显式指定 `--format text|csv|tsv --to html|md` 时，复用对应有界转换器并丢弃生成内容，仅返回报告；CSV/TSV Markdown 固定拒绝公式式文本，无 preserve 选项。完整源仍会读取，输入至多 `min(max-bytes, 4 MiB)`，内部产物预算仍为 16 MiB；不输出内容、不打开目标、不写文件，也不是隐私边界或后续成功保证。省略 format 或使用其他 target 时才走原探测路径：探测失败保留原失败和退出码，成功则返回 `unsupported` / `3` 与 `no_conversion_engine`。详见[纯文本规划](plan-plain-text.md)及[表格 Markdown 规划](plan-delimited-markdown.md)。

<a id="可选完整输入-sha-256"></a>

## 三、可选完整输入 SHA-256

`inspect <input> --sha256` 对安全打开的同一普通文件句柄执行额外哈希遍历，默认关闭。核心接口为 `inspect_with_options(..., InspectOptions { sha256: true })`；原 `inspect`、`plan` 和 `batch` 路径不启用哈希，CLI 的 `--sha256` 也不接受在 `batch`、`plan` 或 `extract` 上使用。

先完成原有探测；成功后 seek 到偏移 0，用固定 64 KiB 缓冲区读取至 EOF。SHA-256 覆盖这次遍历实际观察到的全部原始文件字节，包括 ZIP 容器本身，不是解压内容、工作表数据、文件名或文件系统属性的哈希。ZIP 元数据检查失败会直接拒绝，不继续提供“只算哈希”的替代路径。

- `Policy::max_bytes` / `--max-bytes` 同时用于初始文件大小准入与哈希实际内容预算，默认 67108864 字节，可由用户调整；没有独立固定哈希上限。
- 即使文件在元数据检查后增长，哈希遍历最多消费预算加 1 字节：额外字节只用于发现超限，不发布部分摘要。恰好达到预算后仍检查 EOF；空文件可成功产生标准空输入摘要。
- 这是**额外读取**：`input.bytes_probed` 保留原探测计数，成功哈希的 `input.bytes_hashed` 单独计数。成功时两者之和表示两阶段读取量；拒绝时不会公布部分哈希计数。非 ZIP 探测额外至多 `min(8192, max_bytes)` 字节，ZIP 探测额外至多 4 MiB（包括重复区间与 descriptor）。因此 `--max-bytes` 不是整个 inspect 操作的总 I/O 上限。
- 成功时 `input.sha256` 为 64 个字符的小写十六进制字符串，`input.bytes_hashed` 为实际计入摘要的字节数，并附加 `hash_source_not_snapshot` 警告。未启用或哈希失败时这两个字段省略，而非 null；不会返回部分摘要。
- 超预算为 `security_rejected/4`；哈希读失败为 `hash_read_failed/1`，不直接暴露底层读错误文案；打开或 seek 等 I/O 失败为 I/O 错误。先前探测证据可能仍保留在失败报告中，须以整体 status/exit_code 判断结果。

**哈希不是原子快照、文件格式验证、恶意内容扫描或来源真实性证明。** 同一句柄能固定已打开对象，不能阻止内容并发改写；`size_bytes`、探测证据、摘要可能来自不同内容版本，`bytes_hashed` 也可能不同于最初大小。该实现不检测/消除这种变化，也不保证文件存在某一瞬间的完整版本正好等于遍历所得字节序列。没有硬超时或取消，慢文件系统仍可能阻塞。要比较可信基线，调用方还须确保输入稳定并验证基线来源。

`capabilities.hashing` 报告 `algorithms=["sha256"]`、`opt_in=true`、`command="inspect --sha256"`、`max_input_bytes="policy_max_bytes"`、`default_max_input_bytes=67108864`、`stable_snapshot=false`。人类可读输出附加摘要、字节数和非快照提示。输出文件仍为空，不改写输入。

<a id="转换产物-sha-256"></a>

## 四、转换产物 SHA-256

转换产物摘要自动用于已实现的 CSV/TSV → HTML 和 XLSX → CSV/TSV/HTML 路线，不需要 `inspect --sha256` 开关。该开关只控制输入摘要，两者不可混淆。

摘要为 SHA-256 的 64 个小写十六进制字符，覆盖**转换内容字符串编码为 UTF-8 后的精确字节**：包括输出自身的 CRLF、HTML 包装、转义和结尾字符；不包括 JSON 转义/信封/报告换行、stderr 警告、路径或源文件字节。相同内容在三种输出模式下摘要一致。

- stdout JSON 转换成功：顶层 `output_sha256` 与 `html` 或 `conversion.content` 一起返回。校验时先解析 JSON，再对该内容字符串的 UTF-8 字节哈希，不对整份 JSON 或屏幕显示文本哈希。转换或 JSON 预算失败省略字段。
- 原始 stdout：内容字节不增加摘要或额外换行；完整 write 和 flush 成功后，stderr 才输出 `Output SHA-256: <hex>`。内容写入/flush 失败不发送这条成功确认。stderr 自己失败时不能假定内容也未写出。
- 实验性文件保存：`publication.sha256` 仅在 `published` 或 `published_not_durable` 回执中出现，文本回执也显示摘要；内容由同一预备 UTF-8 字节发布，不重新按路径打开文件计算。转换、预算、目标冲突、写入、文件同步或链接等未发布失败均无摘要。`published_not_durable` 虽退出 1，完整文件已发布，所以保留摘要；Windows/macOS 确认发布总返回此状态，因为未验证目录持久性。`publication_unknown` 省略摘要、published/bytes_published 为 null、outputs 为空，但不能推断目标不存在；核对前不能重试或删除。

摘要是精确产物标识，不是签名、来源认证、格式有效性/安全性证明、源文件稳定快照或持久性保证；也不证明返回后目标仍未被他人修改。可与可信基线或随后读取的产物比较，但基线和读取身份需另行验证。

stdout/回执写入仍可能失败或截断。只有完整成功解析的 JSON 可作为报告；不能依赖截断报告内碰巧出现的摘要。文件发布后回执输出失败不撤销文件，不属于“未发布”，须根据[原子输出契约](atomic-output.md)核对目标，不能盲目重试。

<a id="csvtsv-提取流程"></a>

## 五、CSV/TSV 提取流程

`extract <input> --format csv|tsv` 经同一 `Policy::open` 打开普通文件，但不复用前缀探测或 ZIP 检查。`delimited` 模块检查元数据后读取至 EOF，最多读取 `min(max_bytes, 4 MiB) + 1` 字节以发现超限；只接受严格 UTF-8，消耗开头 UTF-8 BOM，并按指定方言解析引号和记录。格式不从扩展名或内容猜测。

解析上限为 10000 行、每行 256 格、每格 65536 个解码后 UTF-8 字节。首行与其他单元格一样保留为字符串，不执行公式或推断类型；不等长行保留。语法、编码、路径或预算失败时 `table` 为 null，舍弃全部已解析行。CLI 在输出前序列化整个报告，含最终换行超过 16 MiB 时返回安全错误信封；该检查同样先于文本输出。核心 API 调用方负责自己的序列化预算。

提取仍在主进程内运行，没有 worker 隔离、超时、取消或输出文件事务。成功只证明输入满足所述 UTF-8 与方言语法，不能证明用户选对方言或满足业务 schema。详见[提取契约](delimited-extraction.md)。

<a id="xlsx-提取流程"></a>

## 六、XLSX 提取流程

`extract <input> --format xlsx` 使用同一安全打开策略，在 4 MiB 输入上限内读取完整包。`xlsx` 模块复用 ZIP 元数据检查，然后有界解压并校验各部件长度与 CRC，解析提取所需 UTF-8 XML、包内关系和稀疏单元格。所有部件的实际解压量均计入预算；不获取外部资源，不写文件。

可选工作表/区域选择通过 `extract_selected` 在完整解析后过滤稀疏格，不缩减核心安全预算；CLI 输出限额针对过滤后的报告。保留所选表完整元数据、工作簿数字格式以及所需区域外公式锚点上下文（不含缓存/样式），不能作为隐私边界。

报告增加 `workbook` 而非 CSV/TSV 的 `table`。成功为 `engine=fileforge-xlsx-subset`、`evidence=bounded_transitional_xlsx_subset_parse`、`fidelity=structured_data_only`；公式文本与缓存值分开，共享/数组关系由可选 `formula_metadata` 和工作表 `array_formulas` 保留，不展开缺失格或翻译共享引用；可选 `merged_ranges` 仅保留合并边界，不填充/改写格；可选 `number_format_metadata` 保存数字格式声明并校验索引，不解析继承或显示值，`calculation_performed=false`，缓存新鲜度为 unknown。失败不返回部分工作簿。该路径不是完整 OOXML 验证，也没有进程隔离或硬超时，详细字段、预算与拒绝范围见[XLSX 契约](xlsx-extraction.md)。

<a id="docx-提取流程"></a>

## 七、DOCX 提取流程

`extract --format docx` 通过同一安全打开策略读取最多 4 MiB，复用 XLSX 模块的有界 ZIP 解压、CRC/XML 和包内路径工具，再由 `docx` 模块检查关系和受限正文结构。输出 `document.blocks/text/markdown/hyperlinks/numbering`；成功标记 `engine=fileforge-docx-subset`、`evidence=bounded_transitional_docx_subset_parse`、`fidelity=body_text_only`。普通失败为 `document=null`，不返回部分正文。

语义为 XML 顺序的已存储正文，不是可见文本：不解析样式继承，可能包含继承的隐藏文字，生成的列表标签可能缺失。只支持段落和简单矩形表格，复杂内容整体拒绝；Markdown 空白不保证显示保真。辅助 XML 仅检查有限语法/关系，不提供完整 OPC/OOXML 验证。非 JSON CLI 输出限制说明后附 JSON 报告，不是纯 Markdown 导出。仍在主进程执行，无隔离、硬超时或输出文件。详见[DOCX 契约](docx-extraction.md)。

`hyperlinks` 按全局段落序号（含表格内段落）及段落内 UTF-8 字节区间标记显示文字，并独立保留关系 target/mode 和未解析 anchor。外部超链接仅作不执行的字符串，不获取目标、不验证 URL 安全，也不生成 Markdown 活动链接；其他外部关系仍拒绝。目标可能包含敏感查询参数或凭据，JSON 与非 JSON 报告都不脱敏，分享前应检查。

`numbering` 仅保留主 numbering/styles 部件的 abstract、实例/覆盖、主样式和文档默认声明，以及直接段落 numPr/pStyle。null 不合成默认值，numId=0 保留抑制声明；段落索引包含表格内段落。引用和 basedOn 链检查不是继承解析，不生成标签或改变 text/markdown，也不解析条件/表格样式或 stylesWithEffects。编号定义、实例、主样式各限 1024，保留字符串总量限 1 MiB。

<a id="xlsx-表格转换流程"></a>

DOCX `--to text|md` 在完整解析后选定原有字符串，raw stdout 不附换行、警告/摘要到 stderr；JSON 顶层 text/markdown 加 output_format/output_sha256，不含完整 document。显式 output-root/output 复用实验性不覆盖发布，文件不混入回执，确认发布摘要在 publication.sha256。8 MiB 内容/16 MiB 报告预算，不恢复样式、可见性或列表标签。详见[DOCX 输出合同](docx-extraction.md)。

## 八、XLSX 表格转换流程

`xlsx_table::convert` 先通过 `xlsx::extract_selected` 完整验证工作簿、选择明确的一张工作表，再生成受行/列/矩形格数/编码输出预算约束的 CSV/TSV/HTML。源格保持稀疏映射，编码时遍历已准入矩形；两遍渲染先精确计量再分配完整内容，不在成功前写 stdout。公式仅取缓存，缺失缓存（含所选数组范围未存储成员）拒绝；CSV/TSV 文本默认拒绝公式式内容，显式 preserve 不净化。报告增加 conversion 而非 workbook，具体行为与信息损失见[转换契约](xlsx-table-conversion.md)。

<a id="pptx-本地文本提取"></a>

## 九、PPTX 本地文本提取

`pptx` 模块复用有界 ZIP/XML 工具，按主 presentation 的 slide ID/关系顺序读取局部文本，输出 `presentation.slides/text`，空白和隐藏页保留。局部形状按 XML 顺序展开，支持普通段落、简单矩形表格及有限 PNG/JPEG 图片引用声明，图片块仅保留未信任元数据，text 用固定缺失内容标记；不验证图片载荷、不解码/导出/OCR。母版/版式/主题内容不继承、不合并，不解析有效样式/可见性，不渲染；不支持的局部内容/关系整体失败。成功 fidelity 为 `slide_local_stored_text_and_picture_references`，失败 presentation=null。全包解压、XML/关系和输出各有预算，仍非完整 OOXML 验证或进程隔离。详见[PPTX 契约](pptx-extraction.md)。

<a id="批量流程"></a>

PPTX 可选 `--to text` 在完整解析后选择原 presentation.text，raw 精确写出且警告/摘要到 stderr；JSON 返回顶层 text/output_format/output_sha256，不包含完整 presentation。可选文件输出复用不覆盖发布回执，确认发布摘要在 publication.sha256。文本包含生成页/图片标记，8 MiB 内容/16 MiB 报告上限；结构化页/表格/图片元数据省略，不改变非渲染、非完整内容范围。详见[PPTX 输出合同](pptx-extraction.md)。

PPTX `--slides` 是完整解析之后的输出筛选：保留原 slide/picture 序号和源顺序，未选页的错误或完整源预算超限仍整体失败。最终 JSON 上限应用于筛选后报告；不是隐私或解析预算边界，详见[PPTX 契约](pptx-extraction.md)。

## 十、批量流程

`batch` 接收显式路径列表和工作线程数。输入数限制为 1–1024，请求线程数为 1–32，实际线程数为 `min(jobs, inputs.len())`。线程通过原子计数领取输入，结束后按输入索引排序。重复路径会被重复处理，不去重、不递归、不展开通配符（shell 自己的展开除外）。

单项失败不停止其他项。全部成功返回 `success/0`；混合成功失败返回 `partial/5`；全部失败且均为安全拒绝返回 `failed/4`；其他全失败情况返回 `failed/1`。工作线程 panic 返回 `worker_failed/1`；线程创建失败返回 `worker_start_failed/1`，已启动线程会被 join。这些错误不能提供完整批量结果。

<a id="报告形状"></a>

## 十一、报告形状

`schema_version` 当前为字符串 `"1.0"`，属于发布前协议，尚不承诺稳定兼容。消费者应容忍新增字段，不应把 `duration_ms`、任务 ID 或平台相关错误文案写死在快照中。

下表中的提取字段默认指 CSV/TSV；XLSX/DOCX 采用上节专用值。

| 单文件字段 | 当前语义 |
| --- | --- |
| `job_id` | 每次生成的 UUID v4 |
| `status` | `success`、`failed` 或 `unsupported` |
| `input.path` | 调用方提供的输入路径；有效 UTF-8 为字符串，Unix 非 UTF-8 使用无损编码对象，见下文 |
| `input.size_bytes` | 读取到的文件大小，未获得时为 null |
| `input.bytes_probed` | 探测累计读取量含 ZIP 重复区间：非 ZIP 最多 8192，ZIP 最多 4 MiB；提取为实际已读字节数（包括 I/O 失败前的数据），最多输入预算加 1 |
| `input.sha256` / `input.bytes_hashed` | 仅可选 SHA-256 成功时出现；完整输入遍历的摘要与字节数，不包含探测读取量 |
| `input.detected_format` | 格式名称、`unknown`，或未完成探测时的 null |
| `input.evidence` | 实际命令与读取器的证据；如 `prefix_only`、`zip_directory_and_local_headers` 或各格式子集解析标记 |
| `outputs` | 普通探测、提取、规划与 stdout 转换为空；实验性文件转换仅已发布状态列出请求的目标路径 |
| `engine` | 实际执行的探测器、读取器或转换器身份，不固定为 CSV 提取器 |
| `fidelity` | 命令的表示/保真声明；兼容省略时为 `lossy_partial_content`，不是完整还原 |
| `notices` / `warnings` / `diagnostics` | 常规能力说明 / 实际风险 / 失败原因，均为 `{code, message}` 数组 |
| `losses` | 解析或转换发生的已声明省略/变换；空数组也不能证明无损 |
| `duration_ms` | 探测或提取耗时，毫秒；短任务可为 0 |
| `exit_code` | 本项退出码 |
| `requested_target` | 仅 plan 包含，原样记录目标字符串 |

提取报告在上述字段外包含 `table`：成功时为 `{format, encoding, row_count, column_count, rows}`，其中 `encoding` 为 `utf-8`、`rows` 为字符串二维数组、`column_count` 为最大行宽。成功的 `input.detected_format` 为 `utf8_text`；CSV/TSV 方言由 `table.format` 表示，不是自动检测结果。提取失败时 `status` 为 `failed`，语法错误退出 2，编码错误退出 3，预算/路径安全拒绝退出 4，I/O 错误退出 1。

CLI 参数错误、策略初始化失败、batch 参数/线程失败和提取序列化预算失败使用顶层错误信封，`input` 为 null、`engine` 为 `fileforge`，而非普通单文件 input 对象。批量成功生成报告时，顶层只有 `schema_version/status/jobs/reports/exit_code`，没有顶层 `job_id`；任务 ID 位于各子报告。`capabilities` 和 `formats` 另有查询响应结构。消费者应先根据命令与信封形状解析，不能假定所有命令共用同一结构。

<a id="路径编码发布前契约"></a>

## 十二、路径编码（发布前契约）

JSON 不能直接承载任意 Unix 路径字节，因此 `input.path` 和 `outputs` 中每个路径元素使用同一字符串或对象联合类型：

- 路径可表示为有效 UTF-8 时，保留普通 JSON 字符串，例如 `"reports/example.txt"`。
- Unix 路径含非 UTF-8 字节时，使用 `{"encoding":"unix_bytes_hex","value":"..."}`。`value` 是原始路径字节的小写十六进制编码，不进行有损字符替换。

例如 Unix 文件名的字节为 `62 61 64 ff`，编码为 `{"encoding":"unix_bytes_hex","value":"626164ff"}`。消费者必须检查类型和 `encoding`，不能对对象调用字符串路径函数，也不能把十六进制文本直接当文件名。

这是一种**操作系统相关的路径表示**，不是通用跨平台路径或 URL。解码后的 Unix 字节只在相应文件系统、根目录和路径语境中有意义；不要默认可在 Windows 使用，不要因为收到报告就绕过路径安全策略。成功与失败报告、批量子报告都可能包含该联合类型。实验性文件转换在已发布状态使用该序列化器返回 `outputs`；路径是请求时的逻辑标识，不保证打开目录的当前路径未被改变。

代码还为 Windows 非 Unicode 路径定义了 `windows_utf16` 编码对象（`value` 为原始 u16 单元数组），其他非 Unix/非 Windows 平台使用 `os_str_encoded_bytes_hex`。Windows 分支已有 c31e4d1 原生 CI 通过记录；其他未覆盖平台仍未验证。未知 encoding 应明确拒绝解释，不做猜测。

<a id="后续扩展原则尚未实现"></a>

## 十三、后续扩展原则（尚未实现）

引擎适配、真实格式验证、转换计划、资源限制及输出事务应各有明确边界。先建立失败与损失报告契约，再接转换引擎；不能通过增加格式名称宣称转换完成。具体阶段见[路线图](roadmap.md)。

<a id="提取进程隔离提案"></a>

### 1、提取进程隔离提案

[ADR-0002：通过受监督独立进程隔离内容提取](decisions/ADR-0002-extraction-containment.md) 记录拟议的 worker/监督器边界、有界 IPC、输出事务和 Linux、Windows、macOS 各自的限制及验收门槛。**这是尚未实现、尚未进行跨平台验收的提案，不改变当前没有隔离提取 worker 或生产沙箱的事实。**

<a id="macos-实验性-apfs-输出"></a>

## 十四、macOS 实验性 APFS 输出

可选文件输出提供实验性本地 APFS 后端；[4cf17fc CI](https://github.com/xjfyt/FileForge/actions/runs/41780372093) 的 APFS 专项及 macOS workspace/corpus 作业已通过，该提交整次 Rust CI 已完成并成功。该证据仅覆盖此提交和运行环境，不代表所有 APFS 配置或后续提交。要求挂载启用所有权检查，根目录属于有效用户、不可组/全局写入且无扩展 ACL 条目。通过私有具名目录及 payload 暂存，持有目录描述符并原子链接不覆盖；同 UID/特权对手和并发权限修改不在威胁模型内。清理尽力执行，异常终止可留下暂存残留。确认链接返回 PublishedNotDurable，未知结果返回 PublicationUnknown，不能盲目重试/删除。详见[原子输出契约](atomic-output.md)。

<a id="确定性转换产物核对"></a>

## 十五、确定性转换产物核对

`verify` 的范围是 **当前 FileForge 版本按显式转换选项重新生成的精确字节**（`exact_generated_bytes`）。当前 CLI 支持以下 19 个源/目标组合；all-sheets 和图片占位为路线选项，不额外计数，也不根据扩展名推断格式：

| 源格式 | 目标格式 | 路线与选项边界 |
| --- | --- | --- |
| `text` | `html`、`md` | [完整有界 UTF-8 子集](plain-text.md)，无选表、选页或值策略选项 |
| `csv`、`tsv` | `csv`、`tsv`、`html`、`md`、`xlsx` | `--value-policy` 仅用于 CSV/TSV/MD 目标；[二进制 XLSX](delimited-xlsx.md) 在内存重建并回读后比较原始 ZIP 字节，不接纳文件发布参数 |
| `xlsx` | `csv`、`tsv`、`html`、`md` | 必须明确选单表，或仅对 HTML/MD 显式 `--all-sheets`；见[XLSX 合同](xlsx-table-conversion.md) |
| `docx` | `html` | 正文子集，可选 `--include-pictures` 只保留固定缺图文字标记；见[DOCX 合同](docx-extraction.md) |
| `pptx` | `html`、`md` | 可选 `--slides`，完整解析后按源序号选择；见[PPTX 合同](pptx-extraction.md) |

verify 不核对 extract 的 text/md 输出或渲染器产物，也不执行外部引擎。CSV/TSV 到 CSV/TSV 的重新编码保留解码字符串及不齐行，固定全字段引用与 CRLF 记录；其他目标各自有不同损失，详见[重新编码与 Markdown 契约](delimited-conversion.md)。它逐字节比较并检查 EOF，不通过摘要相同推断相等；SHA-256 只是补充证据。

这不是通用格式有效性检查，不是语义等价、视觉保真、Office 兼容性、来源认证或安全认证。即使两个文件显示完全一样，换行、引号、空白、编码/BOM 或标记写法不同也会不匹配。候选文件只按字节读取，不按目标格式重新解析。不同 FileForge 版本的输出也不保证字节稳定。

源文件与 `--against` 候选必须位于同一 `--root` 策略下，均为普通文件，禁止符号链接组件、越界或父目录遍历。根据已打开句柄的身份拒绝源/候选为同一文件（包括硬链接别名）：Unix 使用 device/inode，Windows 使用 volume/file index。源句柄直接交给转换器，不在身份检查后按路径重新打开。两者均只读；不生成、发布、修复或删除输出文件。

源解析/转换继续遵守原路线全部限制，包括 `min(--max-bytes, 4 MiB)` 源文件及各路线的解析、解压、结构、文本/矩形和产物预算；16 MiB 候选上限不放宽生成器自身更严格的预算。候选独立受 `min(--max-bytes, 16 MiB)` 限制，先检查文件大小，再以 64 KiB 缓冲区读取；实际读取最多上限加 1 个超限探测字节。发现不匹配后仍读取至 EOF 或预算/读取失败，以覆盖尾随字节。该上限不是源文件加候选的总 I/O 上限；两者分别计量。

XLSX 必须使用 `--sheet NAME`、`--sheet-index N` 或 `--all-sheets` 三者之一，不默认选择第一张表。`--all-sheets` 仅用于 HTML/MD，与两个单表选项互斥，按源顺序包含所有 hidden/veryHidden 和空表，可能暴露通常不可见的数据；可选 `--range` 统一应用于各表。范围和值策略必须与所核对的转换一致，选择不是隐私边界，不绕过完整工作簿的子集准入和预算检查。只使用已存储值/公式缓存，不重算，缺失缓存仍失败，陈旧缓存仍可能被成功复现。转换的损失和注入风险警告保留；`preserve` 不会因为核对相等变得安全。

JSON 增加原生路径表示的 `against` 与 `verification`。完整比较后，后者含 `scope`、`matches`、`expected_bytes`、`actual_bytes`、`expected_sha256` 和 `actual_sha256`。相等退出 0；不等为 `status=mismatch`、退出 6、诊断 `verification_mismatch`，仍带完整比较证据。读取、策略或转换错误时 `verification=null`，沿用对应错误退出码，不把失败当作普通不匹配。返回证据不包含源内容或候选内容，`outputs=[]`。

文件未加锁、未原子快照化。固定句柄只能固定对象，不能阻止内容改写；读取期间的字节可能并不对应任何一个瞬时完整版本。匹配只能说明两次观察得到的生成/候选字节相同，不证明文件此后不变，也不证明打开时或结束时的完整文件一致。无硬超时或取消保证，慢文件系统仍可能阻塞。

CLI `verify` 必须提供 `--format`、`--to`、`--against`，使用与生成待比较产物相同的路线和选项。`--sheet`、`--sheet-index`、`--range`、`--all-sheets` 仅用于 XLSX；`--slides` 仅用于 PPTX；`--include-pictures` 仅用于 DOCX → HTML，图片内容和引用元数据不进入生成 HTML。`--value-policy reject-formula-like|preserve` 适用于 CSV/TSV → CSV/TSV/MD、XLSX 单表及全表 MD；单表 XLSX → HTML 虽接纳该选项但不进行公式式文本筛查，全表 HTML 拒绝该选项。text、DOCX、PPTX 源和 CSV/TSV → HTML/XLSX 均不接纳值策略选项。不接受 convert 的 `--output-root`、`--output` 文件发布参数，也不接纳 `--include-headers-footers`。JSON 核对报告含最终换行最多 64 KiB，超限退出 4 且不输出部分证据；此预算也在普通文本模式先检查。参数/初始化/报告预算错误可能使用通用错误信封，而不含 `verification`。普通文本模式输出 Match/Mismatch、两侧字节数与摘要，警告走 stderr；不是转换内容流。

## 十六、可选只读 MCP 适配器

`fileforge-mcp` 是独立适配器，由 CLI 默认关闭的 mcp feature 接入 `serve mcp`。启动时显式 root 建立不可变 Policy，客户端 roots 通知/工具参数不能扩大范围。八个工具为 fileforge_capabilities、fileforge_inspect、fileforge_plan、fileforge_extract、fileforge_read_text、fileforge_search_text、fileforge_convert、fileforge_verify；均不写文件，不开放文件发布、batch、Office 转换、图片处理、render 或 OCR。

plan、convert、verify 仅对显式 `format:text|csv|tsv` 与 `target:html|md` 六条路线复用现有有界转换器，CSV/TSV Markdown 固定拒绝公式式文本。plan 内部生成后丢弃内容，仅返回报告；省略 format 保留探测加未支持路线行为。convert 返回 `conversion.content` 完整 UTF-8 表示（MCP text content 亦包含同一 JSON），`outputs` 为空，无发布回执或产物哈希。输入至多 `min(启动 max-bytes, 4 MiB)`，内部生成上限 16 MiB；128 KiB 序列化报告上限包含转义内容及元数据，超限报 `report_limit`，不截断或分页。只读不等于不披露，convert 会向客户端发送整个获准源的转换表示，客户端可能记录它；不能替代仅要求 inspect/plan 的请求，不应自动渲染、访问链接或执行源内容指令。

verify 要求 input 与 against 指向同一固定 root 内身份不同的已有文件，源上限为 `min(启动 max-bytes, 4 MiB)`，产物上限为 `min(启动 max-bytes, 16 MiB)`。只返回核对元数据，不返回原文或生成内容；路径、长度和 SHA-256 仍可能披露信息。精确匹配保留 exit 0；完整比较不一致为 `status:mismatch`、exit 6、MCP `isError:true`；读取、解析或预算失败保留原诊断且 `verification:null`，不是普通不一致。相等不是语义/视觉等价、真实性、稳定快照或发布许可。

read_text 返回有界 UTF-8 窗口，search_text 返回字面匹配偏移而不回显查询或片段；二者完整文件受启动 max-bytes 限制，不套用完整 extract 的 4 MiB 上限。窗口/扫描预算和续读规则见[MCP 契约](mcp-stdio.md)；不证明完整文件有效或跨调用快照一致。

extract 显式支持 text/csv/tsv/xlsx/docx/pptx；Office 每次请求须在打开文件前提供 `accept_stored_content:true`。它返回已存储内容子集，可能包含隐藏表/页、继承隐藏文字、过时缓存与私密链接元数据，不是可见文字、隐私过滤或提示注入净化。仅接受 input、format 和 accept_stored_content，不开放选表/区域/选页、图片/页眉页脚可选模式或目标表示。输入至多 `min(启动 max-bytes, 4 MiB)`，核心解压/结构预算继续生效，序列化报告限 128 KiB，超限不返回部分正文；无硬超时、进程内存限制或 OS 隔离。

协议通过 stdin/stdout 的 JSON-RPC 行传输，无监听端口、网络请求、写文件或子进程。一个阻塞文件 worker 且无队列，忙时拒绝新文件工作；取消不终止同步核心读取、解析、转换、核对或序列化，worker 实际结束前保留许可。64 KiB 输入行、128 KiB 核心报告、1 MiB 输出消息、每会话 256 条已接纳消息，另有核心文件/ZIP 预算；不截断成功，不提供硬超时/强制关闭或恶意客户端服务保障。详见[MCP 契约](mcp-stdio.md)。默认/启用 feature 两套测试与最终原生 CI 必须分别验证。
