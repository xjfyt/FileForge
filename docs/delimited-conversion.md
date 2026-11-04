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
