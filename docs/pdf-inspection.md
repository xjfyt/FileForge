# PDF 前缀证据

`inspect` 对偏移 0 以 `%PDF-` 开始的输入仍返回 `pdf`，`input.evidence` 仍为 `prefix_only`。这不是 PDF 解码、内容提取、结构验证或安全扫描。扩展名不参与判断；不搜索文件内嵌或带前导垃圾的头部。

JSON 的可选 `input.pdf_header` 仅由既有前缀读取产生。没有额外 I/O，最多检查前缀的前 9 字节，不引入 PDF 解析依赖。非 PDF 标签或读取前已被大小/路径策略拒绝的输入不输出该字段。非 ZIP 默认读取预算仍为最多 8192 字节；整个输入必须满足 `--max-bytes`。可选 SHA-256 仍是独立的完整输入有界读取，不保证源文件快照。

`pdf_header.status` 的取值：

- `recognized_version`：严格匹配 `%PDF-d.d`，紧随 CR 或 LF，且头部声明属于 1.0–1.7 或 2.0。
- `unrecognized_version`：同样的单数字版本与行结束语法，但不在以上范围。不表示将来版本已被支持，也不判定整个文档非法。
- `malformed`：已读取字节违反上述限定头部语法。例如 `%PDF-1.x`、`%PDF-1.7 `、`%PDF-1.70`。不改变原有 PDF 前缀标签或探测成功状态。
- `incomplete`：已读取前缀结束时，尚不足以确认上述语法。例如 `%PDF-` 或无行结束的 `%PDF-1.7`。仅描述观察到的前缀，不断言完整文件被截断。

前两种状态提供 `declared_version`，其余省略。版本号是头部声明，不是有效文档版本；未读取 catalog 中可能存在的覆盖声明。LF、CR、CRLF 都可触发头部证据，但不验证后续行或对象。

所有 PDF 前缀结果附带 `pdf_header_only` 警告，并保留通用 `not_validated` 警告。伪造的头部后面即使完全不是 PDF，也可能得到 `recognized_version`。不会报告页数、正文、加密状态、签名有效性、JavaScript 或附件状态，绝不能据此判断文件安全或可读。不解析 xref、对象、流、压缩内容或链接，不渲染、OCR 或调用外部程序。`plan` 的 PDF 转换路线仍 unsupported，`extract --format pdf` 是独立的[正文与框线表格入口](stored-text-extraction.md#pdf-文本层)。

示例：

```sh
fileforge --root /trusted/input --json inspect report.pdf
```

此增量只让已有前缀识别提供可审计的头部声明，不扩大 PDF 内容读取能力。后续内容提取仍需明确解析子集、对象/递归/解压预算、恶意样本测试与隔离策略。

## 能力发现与兼容边界

`capabilities` 和 `formats` 的 `pdf_inspection` 对象公开字段路径、9 字节检查上限、状态、已识别头部版本及未支持的内容能力。`capabilities.features` 增加 `pdf_header_evidence`；`extraction_formats` 另行列出 PDF 文本提取；转换和 validation 列表不因前缀证据改变。

JSON 报告的 `input.pdf_header` 是新增可选字段，`pdf_header_only` 是新增警告。既有前缀标签、`input.evidence = prefix_only` 和退出码不变，但依赖固定字段/警告数量或完整快照的消费者应更新。当前 schema 仍是发布前 `1.0`；按[报告契约](architecture.md)容忍新增字段。

Rust API 与 JSON 兼容性须分别看待：公开 `fileforge_core::Input` 结构增加了 `pdf_header` 字段，因此下游直接使用 `Input { ... }` 字面量构造或未使用 `..` 的穷尽解构需要修改，否则无法编译。手动构造时可为缺少头部证据的输入设置 `pdf_header: None`；解构时明确读取字段或用 `..` 忽略新增字段。通过 `inspect`/`inspect_with_options` 获取报告并访问既有字段的调用方式不受此结构变动影响。当前 crate 为 `0.0.1` 发布前版本，不宣称此增量具有完整 Rust 源码兼容性。
