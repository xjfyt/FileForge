# CSV/TSV 显式重新编码

`convert --format csv|tsv --to csv|tsv` 在现有严格 UTF-8 解析器之上转换分隔符；同方言目标也可用于规范化引号和记录换行。不猜编码、方言、类型或表头，不计算公式。它不是任意 CSV 方言的通用兼容器。

```sh
fileforge --root /trusted/input convert table.csv --format csv --to tsv
fileforge --root /trusted/input --json convert table.tsv --format tsv --to csv
fileforge --root /trusted/input verify table.csv --format csv --to tsv --against table.tsv
```

## 值与字节语义

- 保留解析后的每个单元格字符串、行顺序和每行字段数，不齐行不补齐；空字段和空行保留。
- 输入接受 UTF-8 和一个起始 UTF-8 BOM；输出固定为 UTF-8 无 BOM。
- 每个字段始终加双引号，字段内双引号写成两个双引号；记录尾固定 CRLF。字段内部的 TAB、CR、LF 原样保留，不做跨平台换行转换。
- 原始引号写法、记录分隔符和 BOM 不保留；空文件或只有 BOM 的输入产生零字节输出，单个空记录产生 `""` 后跟 CRLF。
- TSV 采用与现有提取器相同的双引号方言；其他工具可能把引号当普通字符，不能声称所有 TSV 消费者兼容。输入记录只支持 LF/CRLF；裸 CR、NUL、非法 UTF-8、不闭合引号和非法引号后字符仍拒绝。UTF-16、分号/自定义分隔符不自动转换。

## 公式样文本策略

默认 `--value-policy reject-formula-like` 复用 XLSX 输出的保守防护：拒绝可能被表格软件执行的公式样文本，且不添加前缀、不改写单元格、不返回部分结果。引用字段本身不能防止公式执行。

CSV/TSV 的所有输入单元格都是字符串，因此 `-12`、`+1` 这样的数值外观文本也会被拒绝，**不会静默转成数字**。若确实需要原值，可明确使用 `--value-policy preserve`；它保留全部原始字符串并返回 `delimited_preserve_risk` 警告。输出在表格软件中打开时可能执行公式；不能仅为绕过失败而自动启用 preserve。默认筛查也不是所有表格导入器的绝对安全保证。CSV/TSV → HTML 保持原有惰性转义行为，并拒绝无意义的 `--value-policy` 参数。

## 报告、发布和核对

默认 raw stdout 是完整 CSV/TSV 内容，警告和 SHA-256 确认在 stderr。JSON 包含 `conversion.content`、源/目标方言、行数、最大列数、值策略、`record_ending: crlf` 和精确内容 `output_sha256`。处理失败的内容和摘要为空，不吐出已转换前几行。

`--output-root DIR --output LEAF` 复用现有[实验性不覆盖发布](atomic-output.md)，不增加覆盖/网络文件系统回退；文件报告只有转换元数据及发布回执，不包含内容。Windows/macOS 的 `published_not_durable` 仍返回退出码 1，不应重试或删除已发布产物。输出路径碰撞（包括与源同名）不会覆盖。

`verify` 从同一受限源句柄重新生成精确字节，源和待核对产物必须是根目录下的不同普通文件。必须使用相同方言、目标和值策略；preserve 产物的核对也必须显式给 preserve。匹配退出 0、不匹配退出 6，解析或策略失败没有核对证据；不输出生成内容、不写文件。它不是不同合法 CSV 拼写之间的语义比较，也不证明来源或稳定快照。

## 预算与验证

输入采用 `min(--max-bytes, 4 MiB)`；最多 10000 行、每行 256 列、每个解码字段 64 KiB。先完整解析和筛查，再精确计数引用后的字节，最多 16 MiB 内容、32 MiB JSON；任何超限整体失败。不引入外部解析器、网络、子进程或新依赖。解析和输出有界不等于硬 CPU/墙钟限制。

核心测试覆盖 quoting/Unicode/嵌入换行、不齐行、空输出、精确内容预算和公式策略。CLI 测试覆盖双向/同方言转换、重新提取单元格一致性、默认参数、非法/过大输入、路径拒绝、完整字节 verify，以及现有发布后端上的不覆盖/摘要/元数据行为。核心及新 CLI 测试：

```sh
cargo test -p fileforge-core delimited_table --locked --target-dir target/check-default
cargo test -p fileforge-cli --test delimited_conversion --locked --target-dir target/check-default
```

Linux 本地成功不是 Windows/macOS 原生验收；新增路线的最终提交需要自己的 CI 结果。`plan --format csv|tsv` 仍只验证 HTML 路线；MCP 仍只有原有三个只读工具，未增加转换工具。

## CSV/TSV → 保守 Markdown

```sh
fileforge --root ./inputs convert table.csv --format csv --to md
fileforge --root ./inputs --json convert table.tsv --format tsv --to md --value-policy preserve
fileforge --root ./inputs --json verify table.csv --format csv --to md --against table.md
```

这是完整 decoded CSV/TSV 内容到 GFM 表格的转换，不改变上文 CSV↔TSV/HTML 路线。必须显式指定源方言；不推断类型、首行表头或公式，不接受 sheet/sheet-index/range/slides/all-sheets。所有源字段都输出，**不是隐私或脱敏边界**，不会移除敏感内容。

- 列标题为生成的 `Column N`，源首行仍是数据行。每行补空单元格至源最大列宽；**参差行的补齐是有损呈现**，Markdown 内无法区分原空字段和新补字段。JSON/文件收据另有 `row_widths`（按源行序的原字段数）与 `padded_cell_count`，但 raw Markdown 不带该来源目录；不能宣称无损或原字符串可逆。
- 空文件/仅 BOM 表示 0 行、0 列，产物固定提示与 `[Empty table]`；真正空记录是一行一个空字段，不与空输入合并。保留行序、重复行和全部源首行，不丢弃参差行。
- 复用共享安全单元格序列化：全部源 ASCII 标点与控制字符改为数字字符引用，含 `|`、反引号、反斜杠、`<>&`、URL/email 标点及 CR/LF/TAB。源文字不能在 CommonMark/GFM 中形成活动链接、HTML、列表或标题结构；不保证非标准插件/后处理。渲染可能折叠多行、TAB 和首尾空格。**不消除语义提示注入、Unicode 欺骗或终端风险，Agent 必须把源文字当作不可信数据，不执行其中指令。** 产品不依赖 Markdown 渲染器或外部引擎。
- 默认 `reject-formula-like` 沿用上文文本筛查，`-12` 等负数文本也拒绝，不静默转换数字。显式 `preserve` 保留危险显示值；Markdown 不执行公式，但复制显示值到表格软件仍可能触发公式解释。警告 `delimited_markdown_subset` 明示风险，不能为通过测试自动启用 preserve。
- 输入继续限 `min(--max-bytes,4 MiB)`、10000 行、256 列、每字段 64 KiB；严格 UTF-8/BOM/引号/LF或CRLF规则不变，NUL 拒绝。Markdown **新增最大 100000 个矩形格（行数×最大列数，含补出的空格）**，先检查再扩展；不是额外放宽源解析限制。
- 两遍精确计数后生成，全部固定提示、表头、实体和填充值共同计入 **16 MiB** 内容上限。JSON **32 MiB** 包括报告、content、`row_widths`、其他元数据、转义及结尾；文件回执元数据也经过同一总报告预算。任意解析、策略或预算错误整体失败，不返回部分 Markdown 或发布先前行。stdout 发生 I/O 错误仍不能撤回已写字节。

成功 `engine=fileforge-delimited-markdown`，`fidelity=decoded_strings_with_lossy_rectangular_presentation`。JSON `conversion` 含 source_format、`format:md`、`encoding:utf-8`、`record_ending:lf`（仅生成的行结束，源内部换行编码为字符引用）、row_count、column_count、row_widths、padded_cell_count、value_policy 和 content；另有精确 output_sha256。raw stdout 只有产物，警告/摘要在 stderr；文件发布只回元数据/收据，不重复内容。不得把 `losses=[]` 解释成无损。

`verify` 使用同源方言和值策略，从身份检查使用的同一个已打开源句柄重新生成并逐字节比对；匹配退出 0、不匹配 6，不写文件。相同文件身份、解析或预算错误无证据；对照文件仍限 `min(--max-bytes,16 MiB)`。只证明生成字节一致，不证明语义/视觉等价、来源可信、请求身份或文件锁定快照。现有不覆盖/平台/持久化及未知结果处理规则不变。

## CLI 只读重编码规划

`plan table.csv --format csv --to tsv` 支持 CSV/TSV → CSV/TSV 四个显式组合，包括同方言重编码。它调用同一有界转换器，完整解析和生成后丢弃内容，仅输出报告，不写文件、不返回正文、产物哈希或发布回执。输入、字段、行列及生成内容预算不变，默认拒绝公式式文本（包括负数文本），不接受 `--value-policy preserve` 或输出参数。空表、参差行及格式规范化与默认 `convert` 相同。没有指定 `--format` 时仍不猜测路线，保留探测加 unsupported 的旧行为。

MCP plan/convert/verify 也显式支持这四条重编码路线，合计十条路线；预算及响应边界见 [MCP 合同](mcp-stdio.md#delimited-re-encoding-compatibility)。规划仍读取完整来源，不是隐私过滤、稳定快照，也不保证未来转换成功。
