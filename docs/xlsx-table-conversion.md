# XLSX → CSV / TSV / HTML 表格转换

CLI 默认使用 OOXML `lossy` 兼容策略；库的 `Policy::new()` 默认 `strict`。下文未特别注明的 4 MiB 输入、8 MiB 单部件和 32 MiB 解压预算描述严格模式；兼容模式分别为 64 MiB、32 MiB、128 MiB，仍受 `--max-bytes` 和 XML/文本/结构预算限制。实际发生兼容省略时，所有表示与图片导出保留 `lossy_partial_content` 和逐项 `losses`。常规范围说明在 `notices`，实际风险仍在 `warnings`。参见[兼容策略](ooxml-compatibility.md)与[诊断分类](integration-contract.md#诊断分类与消费方迁移)。

这是从受限 XLSX 已存储值生成矩形表格的转换切片，默认显式单表，另可显式将所有表输出到一个 HTML；选定单表也支持下述保守 Markdown，不是 Excel 计算、样式或排版引擎。既有 `extract --format xlsx` 仍返回稀疏结构，不受此命令的矩形填充语义影响。

```sh
fileforge --root ./inputs convert book.xlsx --format xlsx --sheet '销售 明细' --range A1:D20 --to csv
fileforge --root ./inputs --json convert book.xlsx --format xlsx --sheet-index 2 --to tsv
fileforge --root ./inputs convert book.xlsx --format xlsx --sheet-index 1 --range B2:C10 --to html
```

单表路线必须显式指定 `--format xlsx`、`--to csv|tsv|html|md` 和恰好一个 `--sheet NAME` 或 `--sheet-index N`，即使工作簿只有一张表也不默认选择。名称精确且区分大小写，索引一基；两种选择互斥。`--range` 可选，只接受大写 A1 单格或矩形，具体解析边界沿用[XLSX 提取](xlsx-extraction.md)。不将多表拼入一个 CSV/TSV；全工作簿 HTML 使用第五节的显式 `--all-sheets`。当前 `plan` 未接入 XLSX 转换验证；本路线通过 `convert` 执行，不能将 CSV/TSV → HTML 的规划行为套用到此路线。

<a id="范围与预算"></a>

## 一、范围与预算

整个工作簿先经过原有安全打开、ZIP/CRC/XML/关系及 XLSX 子集验证与预算，再选择工作表和区域；未选区域的解析错误或超预算仍导致失败。选择不是沙箱或隐私保证。输入最大 `min(--max-bytes, 4 MiB)`，实际解压总量 32 MiB，以及单部件、XML、字符串和所有显式单元格预算均保持不变。

- 有 `--range`：输出该矩形的所有位置，包括空行/格，输出左上角对应范围起点，不额外补 A1 到起点的区域。
- 无 `--range`：从 A1 到所选表显式存储格的最大行号、最大列号，包括仅带样式的空格；不使用 dimension 声明或合并范围扩张边界。稀疏远端格也可能使矩形超限，需显式缩小范围。
- 空工作表且没有范围：零行零列，CSV/TSV 内容为空，HTML 为有效空表格文档。显式空区域仍输出其矩形内的空字段。
- 矩形最多 10000 行、1024 列、100000 个位置，三项同时限制。计量的是展开后的行列乘积，不是源显式格数；巨大区域先拒绝，不分配巨大二维表。
- 完整转换内容最多 16 MiB，包含全部引号/转义/分隔符/HTML 包装和结尾；JSON 报告最多 32 MiB，包含 JSON 转义及最后换行。先检查精确编码长度再生成内容，完整准备后才写 stdout。

<a id="已存储值与信息损失"></a>

## 二、已存储值与信息损失

- string、number、date、error 使用已解析的存储字符串。数值保留词法形式，日期序列不转日期，不按样式格式化；布尔值变为 `TRUE` / `FALSE`。
- 公式输出**已有缓存值，不输出公式表达式**；普通、共享和数组公式都不计算或翻译，缓存可能过期。
- 所选显式公式格没有缓存时整个转换失败；所选矩形与数组公式范围相交时，其中未存储/无缓存的数组成员也会失败，不把它们伪造成空结果。缓存的空字符串是已有值，可输出空字段；未选范围中的缺失缓存不会触发此转换检查，但全工作簿解析仍必须成功。
- 缺失的普通格与显式空格输出空字段，与空字符串的区别丢失。合并区域不复制左上角值，不删除其他已存储格；无表头推断。
- CSV/TSV/单表 HTML 产物不包含工作簿元数据、公式锚点、公式表达式、样式、数字格式、合并结构、图表、图像或打印布局。位置通过 `conversion.range` 和行列顺序表达，不提供逐格原始坐标字段。

成功报告 `engine=fileforge-xlsx-table`、`fidelity=stored_cell_values_only`，并附 `xlsx_table_values` 能力说明（`notices`）。若源提取已有兼容省略则保留 `lossy_partial_content`。`losses=[]` 不能解释为无损转换；表示范围在能力说明和本契约中列明。

<a id="csvtsv-公式注入策略"></a>

## 三、CSV/TSV 公式注入策略

`--value-policy reject-formula-like` 为默认值。对输出到 CSV/TSV 的字符串、error 和 date 文本执行保守检查；有限数值和布尔类型不按文本前缀误判。例如数值 `-1` 可保留，而字符串 `"-1"` 默认拒绝。

检查会跳过前导空白、控制字符以及一组常见零宽/BOM/方向控制字符，再拒绝以 `=`、`+`、`-`、`@` 或对应全角字符开头的文本；以 TAB/CR/LF 开头的文本也拒绝。检查不会修改原字符串，不默默增加单引号或空格。它不是对所有表格软件/区域设置/导入方式的通用安全保证，导入器仍可能重新解释类型和值。

只有用户明确需要保留原文本时才选择：

```sh
fileforge --root ./inputs convert book.xlsx --format xlsx --sheet-index 1 --to csv --value-policy preserve
```

**preserve 保留潜在可执行公式文本，不净化内容。CSV/TSV 引号不是公式保护。** 用 Excel/WPS 等打开文件可能将文本当作公式执行；不要直接打开来源不可信的 preserve 输出。只是阅读时优先用 HTML，其单元格内容保持惰性文本。CSV/TSV 成功均附 `spreadsheet_import_risk` 警告；策略在 JSON 中序列化为 `reject_formula_like` / `preserve`。HTML 不执行这项表格导入筛查，策略字段仍记录请求值。

CSV 使用逗号、TSV 使用 TAB，每一格均加双引号，内部双引号加倍，行结束使用 CRLF，无 BOM。保留字段内分隔符与换行；原文仍可能含终端控制字符，不能把 raw stdout 或 JSON 包装当作终端净化结果。

HTML 输出独立 UTF-8 文档、静态 CSP 与保留空白的表格样式；转义 `& < > " '`，不创建链接、脚本或远端资源。CR 和部分 C0 控制字符使用字符引用；C1 和双向/Unicode 显示效果不净化。存储 NUL 无法忠实表示为 HTML，返回失败而非替换。浏览器布局和 Unicode 显示不构成源 Excel 样式保真。

<a id="输出与错误"></a>

## 四、输出与错误

未指定输出文件时，无 `--json` 的 stdout 仅包含转换内容，警告/失败诊断走 stderr；`--json` 返回基础报告加 `conversion`：

- 成功：`{format, sheet_name, range, row_count, column_count, value_policy, content}`。
- 核心转换失败：`conversion=null`，无部分内容。参数、策略初始化和 JSON 序列化预算失败可能使用顶层错误信封，不含 conversion。
- 默认 stdout 模式中 `outputs=[]`。可选成对 `--output-root DIR --output LEAF` 启用[实验性 Linux / Windows 本地 NTFS / macOS 受所有者控制的本地 APFS 原子不覆盖文件保存](atomic-output.md)，文件模式保留转换元数据和警告、不含 content，增加明确发布/同步状态。shell 重定向由调用方负责，可能在程序开始前截断目标，切勿将目标指向输入文件。

退出 2 用于参数/选择/畸形 XLSX；退出 3 包括不支持特性、`xlsx_missing_formula_cache`、`xlsx_formula_injection_risk`、`xlsx_unrepresentable_html`；预算/路径拒绝退出 4，I/O 退出 1。CLI 缺少工作表选择在打开输入前参数拒绝；核心直接调用缺选择时为 `xlsx_sheet_required/3`。

成功不保证 stdout 写入原子性，broken pipe 等写入失败仍可能让接收端得到截断内容。没有硬超时、取消或 worker 隔离，输入并发改写不受阻止。

`capabilities.conversions` 列出此显式 XLSX → CSV/TSV/HTML 路线，`formats` 的 `conversion_input` / `conversion_output` 也列入相关格式（不能将两个列表的任意组合视为支持路线）；能力描述包含工作表必选、可选范围、预算、默认策略、保留风险和无公式计算，不声明其他 XLSX 转换。

<a id="转换内容-sha-256"></a>

## 五、转换内容 SHA-256

成功 stdout JSON 报告增加顶层 `output_sha256`，针对解码后的 `conversion.content` 的精确 UTF-8 字节，不含 JSON 包装/换行；CSV/TSV 的 CRLF、引号和 HTML 自身包装均计入。raw stdout 内容不变，完整写入并 flush 成功后才向 stderr 输出摘要；内容写失败无成功摘要确认。文件模式只在 `published` / `published_not_durable` 的 `publication.sha256` 中返回摘要；未发布失败省略。

摘要不表示公式缓存新鲜、转换无损、内容安全、源文件快照或来源真实，也不能证明文件持久性。回执输出失败不能撤销已发布的文件。完整范围与失败语义见[转换摘要契约](architecture.md#四转换产物-sha-256)。

<a id="验证"></a>

## 六、验证

```sh
cargo test --locked -p fileforge-core xlsx_table
cargo test --locked -p fileforge-cli --test xlsx
cargo test --locked -p fileforge-cli --test convert
```

测试覆盖稀疏矩形及边界、类型和引号、空区域、已有/缺失缓存、缺失数组成员、公式注入拒绝/保留、HTML 转义与 NUL 拒绝、raw/JSON 预算及失败无部分输出。测试不等于所有 Excel/WPS 导入行为的安全证明。

## 五、显式全工作簿离线 HTML

```sh
fileforge --root ./inputs convert book.xlsx --format xlsx --to html --all-sheets
fileforge --root ./inputs --json convert book.xlsx --format xlsx --to html --all-sheets --range A1:D20
fileforge --root ./inputs --json verify book.xlsx --format xlsx --to html --all-sheets --range A1:D20 --against book.html
```

`--all-sheets` 是显式 opt-in，**包含全部 visible、hidden 和 veryHidden 工作表及空表，可能导出平常界面看不到的数据**。默认单表路线不变，也不默认选择第一张表。此节 HTML 路线使用 `convert/verify --format xlsx --to html`，与 `--sheet`、`--sheet-index`、`--value-policy` 冲突；`--slides`、CSV/TSV 目标及其他源格式一律拒绝；另支持第七节的全表 Markdown。`extract` 不接受此选项。

- 一个独立 HTML 按工作簿原序为每表生成 section、固定 `Sheet N` 标题、转义的源表名及固定可见性说明。隐藏状态不导致过滤，也不模拟 Excel 可见区域。空表保留标题和空 table。
- 同一次完整工作簿解析后转换所有表，不重复打开/解包源文件。有 `--range` 时同一矩形作用所有表；没有时各表独立从 A1 到显式存储格最大坐标。range **不是隐私、访问控制或解析预算边界**；表名、状态、其他表以及全篇解析仍保留/执行。
- 所有表复用上文缓存值、空格填充和格式损失语义。所选区域中任何普通/共享/数组公式缺缓存，整个转换失败；范围外缺缓存不触发此转换检查，但源解析错误仍会失败。不计算、翻译或刷新公式；保留负数词法值、数值日期序列和可能过时的缓存，不还原格式、合并填充或视觉布局。
- 每表仍最多 10000 行/1024 列，但**全工作簿矩形位置合计最多 100000 格**，包括补出的空位置；不是每表各享一份。每表片段计入同一个 **16 MiB** 完整输出上限（含全部标题、转义和 HTML 包装），最终 JSON **32 MiB**。源 4 MiB、全篇 ZIP/XML/字符串/显式单元格上限不变。任何后续表失败都不会输出/发布先前表的部分内容；stdout 写入故障仍无法回滚已写字节。
- 固定离线 CSP，不包含活动源链接、脚本、图片或外部资源。源表名只进入转义文本；NUL 和不可表示的 C0 表名控制字符失败。单元格沿用既有 HTML 转义与 NUL 拒绝规则。没有新渲染器或解码器；浏览器空白/Unicode 呈现不是 Excel 保真，也不是提示注入净化。

成功报告使用 `engine=fileforge-xlsx-workbook-html` 和 `xlsx_all_sheets_html` 警告。JSON 的 `conversion` 含 `format:html`、`scope:all_worksheets_including_hidden_and_very_hidden`、`content`，以及 `sheets`：每表原一基 `source_index`、源 `name`、`visibility`、实际输出 `range`、`row_count`、`column_count`。这些源名本身不可信。另有精确 `output_sha256`。裸 stdout 只有 HTML，隐藏数据/缓存风险警告和摘要写 stderr。

配对 `--output-root DIR --output LEAF` 使用[现有原子不覆盖发布](atomic-output.md)，收据保留 scope/sheets，不重复内容；所有平台、文件系统及未确认持久化限制不变。同参数 `verify` 通过同一已打开源句柄再生成并逐字节比较：匹配退出 0，不同退出 6；同文件身份/解析/预算错误不输出证据。对照文件仍限 `min(--max-bytes,16 MiB)`，不是视觉/语义等价、源真实性或锁定快照证明。

## 六、选定工作表 → 保守 Markdown

```sh
fileforge --root ./inputs convert book.xlsx --format xlsx --sheet-index 1 --range B2:D20 --to md
fileforge --root ./inputs --json convert book.xlsx --format xlsx --sheet '销售 明细' --to md --value-policy preserve
fileforge --root ./inputs --json verify book.xlsx --format xlsx --sheet-index 1 --range B2:D20 --to md --against table.md
```

此节描述显式单工作表（名称或索引恰好一个）的 `--to md`；全表使用第七节的 `--all-sheets`，不接受 `--slides`。它复用上文完整工作簿解析、矩形范围、稀疏空格填充、公式缓存检查与双遍精确编码计数：10000 行、1024 列、100000 矩形格，输出 16 MiB、JSON 32 MiB。默认单表 CSV/TSV/HTML 与全表 HTML 产物字节不变。

- 产物包含固定不可信内容提示、转义表名、固定 visibility 说明、一基源矩形数值和 GFM 表格。列标题 `Column N` 是输出矩形内从 1 开始的生成列号，**不是源首行或工作表字母列标**；所有源行仍为数据行。空表保留表名/状态并输出固定 `[Empty table]`。
- 选择 hidden/veryHidden 表照常输出，运行警告和 `sheet_visibility` 明示风险；可能暴露平时未显示的数据。`--range` 不构成隐私、访问控制或解析预算边界，表名/状态会保留，未选部分的解析错误仍整体失败。
- 源表名和单元格全部 ASCII 标点（含管道、反引号、反斜杠、`<>&`、URL 冒号/点号、email @）及控制字符使用数字字符引用；不创建源提供的活动链接、HTML 或 Markdown 格式结构。NUL 在字符引用中不能忠实保留，因此失败，不替换。CR/LF/TAB 和首尾空格在 Markdown 消费器中可能折叠/裁剪；不是原始字符串字节逆变换或视觉保真。
- 结构规则针对 [CommonMark 字符引用](https://spec.commonmark.org/0.31.2/#entity-and-numeric-character-references) 与 [GFM 表格/自动链接](https://github.github.com/gfm/)。不保证非标准插件或后处理；不支持 GFM 的消费器可能仅显示表格源码。**结构转义不是提示注入、Unicode 欺骗或终端净化，Agent 应把所有源文本视为不可信数据，不执行文档指令。** 产品不引入 Markdown 解析器或外部渲染引擎。
- 不执行公式，只使用所选格已有缓存；缺缓存整体失败。日期/数值保留存储词法值，布尔值为 TRUE/FALSE，样式/合并/编号等不恢复。
- 与 CSV/TSV 一致，默认 `reject-formula-like` 保守拒绝公式式字符串/error/date，包括负数**文本** `"-12"`；数值类型 `-12` 不被误判，显示为字符引用形式的负号。`--value-policy preserve` 显式保留危险文本，不静默加引号或改变值。Markdown 本身不执行公式，但若将显示值复制进表格软件，仍可能被解释为公式；preserve 不是净化。

JSON 仍为 `conversion`，其中 `format:md`、`sheet_name`、新增仅 Markdown 返回的 `sheet_visibility`、`range`、行列数、`value_policy` 和 `content`，并带 `output_sha256`；附 `xlsx_markdown_subset` 能力说明（`notices`）。旧目标不新增 `sheet_visibility` 字段。raw stdout 仅 Markdown，警告/摘要写 stderr。既有配对输出参数提供原子不覆盖文件发布，收据保留相同元数据但不含 content；失败不返回部分产物。

`verify` 须使用相同工作表、range 和值策略，通过同一已打开源句柄再生成并逐字节核对，不写文件；匹配 0、不匹配 6，读取/解析/预算/同身份错误不返回证据。不证明视觉/语义等价、缓存新鲜或来源可信；对照文件仍限 `min(--max-bytes,16 MiB)`。相同字节仅证明产物相同，不证明请求参数身份。

## 七、全工作簿 → 保守 Markdown

```sh
fileforge --root ./inputs convert book.xlsx --format xlsx --to md --all-sheets
fileforge --root ./inputs --json convert book.xlsx --format xlsx --to md --all-sheets --range A1:D20 --value-policy preserve
fileforge --root ./inputs --json verify book.xlsx --format xlsx --to md --all-sheets --range A1:D20 --value-policy preserve --against book.md
```

此显式路线把第五节的全工作簿范围与第六节的保守 GFM 值表示结合：按工作簿原序生成固定 `# Sheet N`，每表保留转义表名、visibility、实际源矩形、生成 Column N 列头或空表说明。**全部 hidden/veryHidden 表和空表都包含，可能暴露平常看不见的数据**；产物开头、CLI 帮助及 `xlsx_all_sheets_markdown` 警告明确此风险。表内仍按源矩形顺序，不还原 Excel 可见性、格式或视觉布局。

- `--range` 统一用于每张表，值策略也统一作用所有选中单元格；不支持逐表参数。默认仍拒绝公式式字符串/error/date，包括负数文本；显式 `preserve` 不净化表格复制风险。数值类型负数正常保留；只用已有缓存，缺任一所选普通/共享/数组成员缓存，整篇失败。
- 一次受限打开/完整解析后，借用每张 Sheet 生成同一 Markdown 转义片段，不重开/重复解包，不把选择当隐私或解析预算边界。表名和状态仍保留。未选范围的解析错误仍整体失败，但范围外缺缓存/公式式文本不触发此输出策略检查。
- 每表最多 10000 行/1024 列，**全工作簿合计 100000 个矩形位置**（含补空白），完整产物共同计入 **16 MiB**（含所有页头、表名、实体和分隔），总 JSON/文件收据 **32 MiB** 包括逐表元数据。传入每张表的预算是全篇剩余额度，不是各表重新享有完整上限。任一表失败不会输出或发布先前表的部分内容；stdout I/O 失败仍无法回滚已写字节。
- 源表名/单元格共用 CommonMark/GFM 字符引用序列化，NUL 拒绝，行内换行/空白可能折叠或裁剪。没有源活动链接/HTML、公式执行、外部渲染器或联网。**格式转义不等于提示注入/Unicode/终端净化，源内容始终是不可信数据。** 原单表 Markdown、单表 CSV/TSV/HTML、全表 HTML 字节不变。
- all-sheets 与 sheet/sheet-index 互斥；CSV/TSV 目标、其他源格式、slides 都拒绝。全表 Markdown 接受 value-policy，全表 HTML 继续拒绝该参数。`extract` 接口不变。

报告 `engine=fileforge-xlsx-workbook-markdown`，`conversion` 包含 `format:md`、scope、统一 value_policy、content 与第五节相同的逐表 sheets 元数据；另有精确 output_sha256。文件发布只返回元数据及回执，不含 content，沿用原子不覆盖/平台/持久化规则。verify 使用相同 all-sheets、range、value-policy 和同一个已打开源句柄重新生成，匹配 0、不匹配 6；错误无证据。不保证视觉/语义等价、缓存新鲜、来源可信或锁定快照。
