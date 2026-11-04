# XLSX → CSV / TSV / HTML 表格转换

这是从受限 XLSX 已存储值生成单张矩形表格的转换切片，不是 Excel 计算、样式或排版引擎。既有 `extract --format xlsx` 仍返回稀疏结构，不受此命令的矩形填充语义影响。

```sh
fileforge --root ./inputs convert book.xlsx --format xlsx --sheet '销售 明细' --range A1:D20 --to csv
fileforge --root ./inputs --json convert book.xlsx --format xlsx --sheet-index 2 --to tsv
fileforge --root ./inputs convert book.xlsx --format xlsx --sheet-index 1 --range B2:C10 --to html
```

必须显式指定 `--format xlsx`、`--to csv|tsv|html` 和恰好一个 `--sheet NAME` 或 `--sheet-index N`，即使工作簿只有一张表也不默认选择。名称精确且区分大小写，索引一基；两种选择互斥。`--range` 可选，只接受大写 A1 单格或矩形，具体解析边界沿用[XLSX 提取](xlsx-extraction.md)。不支持多工作表拼接。当前 `plan` 未接入 XLSX 转换验证；本路线通过 `convert` 执行，不能将 CSV/TSV → HTML 的规划行为套用到此路线。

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
- 输出不包含工作簿元数据、公式锚点、公式表达式、样式、数字格式、合并结构、图表、图像或打印布局。位置通过 `conversion.range` 和行列顺序表达，不提供逐格原始坐标字段。

成功报告 `engine=fileforge-xlsx-table`、`fidelity=stored_cell_values_only`，并附 `xlsx_table_values` 损失/缓存警告。`losses=[]` 不能解释为无损转换；具体损失在该警告和本契约中列明。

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
