# CSV/TSV → 单表 XLSX 文本子集

这是实际、受限的工作簿生成路线，不是 Excel 渲染、原文件复制或所有消费者兼容认证。不使用外部 Office 引擎，不执行源内容。

```sh
fileforge --root /trusted/input --json convert table.csv --format csv --to xlsx --output-root /trusted/output --output table.xlsx
fileforge --root /trusted/input --json convert table.tsv --format tsv --to xlsx --output-root /trusted/output --output table.xlsx
# comparison artifact 也必须在 --root 内；--against 是已有文件而不是输出位置。
fileforge --root /trusted/input --json verify table.csv --format csv --to xlsx --against table.xlsx
```

## 输入与值语义

- 显式 `--format csv|tsv`；复用既有严格完整 UTF-8 CSV/TSV 解析，不猜编码、方言或文件类型。仅移除一个开头 BOM；原引号写法、记录分隔符和 BOM 不可从产物还原。
- 固定一个可见 `Sheet1`，源行、字段顺序不变。每个存在字段（包括空字符串）写成带坐标的 `inlineStr` 单元格；不把首行当标题，不补齐参差行。回执包含 `row_widths`、行数、最大列数和实际格数。缺失字段没有单元格，空字段有显式空文本节点。
- 空输入生成空 `sheetData`；空记录仍是一个空文本字段。消费者可能合并“缺失”与“显式空文本”或不保留尾部空行/格，不能以重新保存后的文件保证原始行宽。
- 所有字段都是文本：`001`、`-12`、`=1+1`、`@SUM(A1)` 等保持文字，不创建公式节点，也不插入额外单引号。不生成超链接、宏、外部关系、命名区域、图片、样式、计算缓存或日期/数字类型。
- 因类型已固定为文本，本路线不使用 `--value-policy`，显式传入任意该选项均失败。其他 CSV/TSV 输出路线原有默认公式式文本筛查不变。
- XML 内容进行转义；CR 用字符引用保留，LF/TAB 保留，`xml:space="preserve"` 保留首尾空格。拒绝 XML 1.0 禁止的控制字符（TAB/LF/CR 除外）和 U+FFFE/U+FFFF，NUL 已由源解析器拒绝。不静默替换、截断或删除内容。
- 字面 `_xHHHH_` 的起始下划线用 `_x005F_` 保护，包括自身、相邻或重叠拼写，按一次从左至右的 OOXML 解码保留原文。其他 Unicode（含 C1、双向控制）不净化，不保证终端显示安全。

## 独立消费者与安全边界

公式式输入在生成文件中是明确的文本，**不是以后任意操作下均安全**。复制粘贴、编辑、导出为 CSV 或非兼容消费者可能重新解释文本；产物仍可包含不可信指令或私人内容。不能把它当作提示注入防护、内容可信性证明、隐私过滤或视觉还原。

已安装的 openpyxl 3.1.5 可用于合成普通字符串、Unicode、CR/LF/TAB、空单元格及无公式类型检查，但它的 inlineStr 读取不做 OOXML `_xHHHH_` 解码。例如源字面 `_x0041_` 的规范保护写法 `_x005F_x0041_` 会被它按拼写返回。特殊转义的精确往返以生成 XML 和 FileForge 自身单次解码的测试为依据，不把 openpyxl 当作这一语义的判定器。没有运行 Excel/LibreOffice 或宣称所有版本兼容。

另外，微软列出每格最多 253 个换行符；本路线不单独检查这一消费者显示限制。多行大格保留存储内容，不承诺 Excel 可见显示或重新保存无变化。

每格至多 32767 UTF-16 编码单元（补充字符计两个），这是保守实现边界，超限失败不截断。微软列出的 Excel 每格字符上限为 32767；此处用 UTF-16 单位保守限制，并不等同验证其他 Excel 限额或可见显示：[Excel specifications and limits](https://support.microsoft.com/en-us/excel/excel-specifications-and-limits?facet1=marketing)。

## 预算与确定性

- 源完整读取继承 4 MiB、10000 行、256 列、每字段 64 KiB UTF-8 上限及路径/句柄策略。
- 全表实际存在字段合计至多 100000；参差缺失字段不补空、不计格。
- 生成的全部五个 XML/关系部件合计至多 8 MiB，转义后的字节也计入。每次追加前检查；全部构建成功才生成 ZIP。
- ZIP 至多 16 MiB。固定五个内部条目、顺序、1980-01-01 时间、Unix来源标记与权限，Stored 无压缩；无源路径/文件名进入包路径。固定 ZIP 结构开销小于 4 KiB，加上 8 MiB XML 上限，因此 ZIP 的 16 MiB 防御上限不会成为可独立触及的边界。
- 全部 JSON/文件回执（含 `row_widths`、来源/目标路径及所有发布结果）至多 1 MiB，在接触输出目录前序列化检查。二进制内容绝不放入 JSON。
- **发布前额外强制内存回读**：将生成 ZIP 的原始内存字节交给现有 XLSX 解析器，不重新打开源、不写临时文件。完整执行其 4 MiB ZIP、单部件 8 MiB、全部解包 32 MiB、每 XML 100000 节点/400000 事件/8 MiB 保留字节等既有规则，任何失败均拒绝。解析后逐格核对源坐标、字符串及无公式，成功回执标记 `current_reader_roundtrip_checked=true`。不改变既有解析器安全上限。
- 两层预算都必须通过：8 MiB XML/16 MiB ZIP/100000格是写入器防御上限，公开转换实际还受更小的 4 MiB ZIP 和读取器 XML 成本约束。inlineStr 每格至少三个节点，展开命名空间按使用次数计费，因此许多短字段会在几万格时先失败；不能把100000理解为承诺可写的数量。不截断、不丢字段，也不自动切分工作簿。
- 回读增加一次有界 ZIP/XML 解析及一份临时 Workbook 内存，检查结束即释放，随后仍发布原始生成字节。不是 OS CPU/内存硬隔离。源只读取一次；`verify` 同样重建、回读，再比较ZIP字节。
- 保证范围是当前读取器**内置默认预算**和保存的文本内容，非所有消费者/所有用户设置。用户指定比产物更小的 `--max-bytes`、以后改变预算或读取时文件被修改仍会失败；不承诺任意环境的成功。

同一 FileForge 版本和显式方言生成确定性字节；不承诺不同未来版本 ZIP 字节永不变。`verify` 复用已打开的源句柄，比较全部 ZIP 字节及 EOF；差异退出 6，同文件/硬链接拒绝，不写文件。这是可重现产物比较，不是 Excel 有效性、视觉或语义一致性验证，也不是并发修改下的不可变快照。

## 输出与冲突

`convert --to xlsx` 必须同时指定 `--output-root` 和单叶 `--output`，即使 `--json` 也不能省略。没有二进制 stdout/重定向模式。JSON/人类输出只有有界回执、摘要和警告，不包含输入单元格值或包字节。

源格式必须 CSV/TSV；`--sheet`、`--sheet-index`、`--all-sheets`、`--range`、`--slides` 和 `--value-policy` 均拒绝。任何源解析、XML、字段/总预算错误都无部分产物。复用[原子不覆盖发布](atomic-output.md)；不支持文件系统不降级写入，已有目标不覆盖。Windows/macOS 的 `published_not_durable` 与不确定结果沿用现有回执语义，不可因非零退出盲目重试或删除。

测试覆盖源文本往返、公式式文本无公式、转义/CRLF/Unicode/空字段、确定性 ZIP、字段/写入器格数/全篇 XML 精确边界、公开路线额外回读的4 MiB/节点边界、恶意输入、参数冲突、文件回执、不覆盖和精确 verify。旧转换路线保持原字节契约。
