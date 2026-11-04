# ADR-0004：PDF 文本提取必须先满足资源与完整性边界

- 日期：2026-11-04
- 状态：采用当前接入限制；下述两条实现路线均未实现或验收
- 范围：离线 PDF 存储文本提取，不包含 OCR、渲染或版式转换
- 相关：[ADR-0002](ADR-0002-extraction-containment.md)、[AnyDoc Rust POC](../anydoc-rust-poc.md)

<a id="决策"></a>

## 一、决策

暂不把 AnyDoc/pdf-inspector 直接接入主 CLI 进程处理不可信 PDF。输入大小、返回字符串长度和页数限制不能证明解析期间的内存或运行时间有界。也不能仅用 lopdf 的 `*_with_limit` API 替换现有调用，就宣布满足生产资源隔离要求。

保留两条明确路线：**受监督、资源受限的解析 worker**，或 **自行实现且严格拒绝超出语法范围的有界 PDF 子集**。严格隔离不可用时，不静默降级到同进程通用解析。现有生成夹具实验仍是实验，不是主产品 PDF 提取能力。

<a id="审计范围与来源"></a>

## 二、审计范围与来源

本次仅阅读已缓存的官方 crates.io 源码，并核对归档 SHA-256 与实验锁文件。版本是 AnyDoc **0.2.4**、pdf-inspector **1.25.2**、lopdf **0.45.0**，不是对其他版本的结论。

- pdf-inspector 归档 SHA-256：`ef5970f05a55de82c8d6d6fd5f8ff162b50fc7828cc1fd0abd965abad6fcbc5b`
- lopdf 归档 SHA-256：`bfffda0fe1ab0157e1a13c14bebd3f28671f2fccb7922f0722ec53926e6922d3`
- 锁定来源与版本：[实验 Cargo.lock](../../experiments/anydoc-rust/Cargo.lock)

以下为**代码审计发现和风险推导**，没有执行恶意 PDF、内存耗尽、崩溃或漏洞利用测试；不声称已证明某个攻击样本可利用，也不把既有正常夹具 smoke test 当作这些风险的验证结果。行号对应上述固定版本的 `.rs` 原始源码。

<a id="1-页数与单流限制不等于总资源预算"></a>

### 1、页数与单流限制不等于总资源预算

[pdf-inspector `src/lib.rs`](https://docs.rs/crate/pdf-inspector/1.25.2/source/src/lib.rs) 第 4370–4389 行将加载阶段 object/xref streams 的单流解压预算设为 8 MiB，另有部分 CMap/字体检查路径显式复用该上限；它不是所有 PDF 流解码的统一上限，也不是文档累计预算。其注释明确指出 lopdf 会在加载阶段提前展开所有 object streams。第 4338–4367 行检查可读页数，但部分对象缺失仅产生启发式警告，文档仍可返回成功。

[pdf-inspector `src/extractor/mod.rs`](https://docs.rs/crate/pdf-inspector/1.25.2/source/src/extractor/mod.rs) 第 337–350 行先完整加载文档、构造字体映射，再把 `page_filter` 交给文本提取。页选择不是解析前的总对象、总解压或总分配限制。

<a id="2-嵌入字体仍有无界解压路径"></a>

### 2、嵌入字体仍有无界解压路径

[pdf-inspector `src/extractor/fonts.rs`](https://docs.rs/crate/pdf-inspector/1.25.2/source/src/extractor/fonts.rs) 第 2437–2447 行 `font_file_data` 调用 `stream.decompressed_content()`，未传入上限。

[lopdf `src/object.rs`](https://docs.rs/crate/lopdf/0.45.0/source/src/object.rs) 第 875–886 行明确说明该 API 不限制解压输出；加载时设置的 `LoadOptions::max_decompressed_size` 不会自动约束后续每一次流解码。

<a id="3-有界解压之后的-predictor-分配未使用相同预算"></a>

### 3、有界解压之后的 predictor 分配未使用相同预算

同一份 lopdf `src/object.rs` 第 1051–1089 行先限制 Flate 解压字节，再调用不接收预算的 `decompress_predictor`。第 1215–1249 行从 `/Columns`、`/Colors`、`/BitsPerComponent` 计算 predictor 参数；第 1299–1303 行按 `colors` 分配 `vec![0u16; colors]`。

[lopdf `src/filters/png.rs`](https://docs.rs/crate/lopdf/0.45.0/source/src/filters/png.rs) 第 88–94 行按 `bytes_per_row` 为两行预留并初始化内存。这里的 `try_reserve` 可报告分配失败，但不是应用预算：成功预留后仍会按输入提供的行宽初始化。不能仅凭压缩输出上限，推导这些中间分配也受相同上限约束。

<a id="4-超限可能表现为成功的空页"></a>

### 4、超限可能表现为成功的空页

[pdf-inspector `src/extractor/content_decode.rs`](https://docs.rs/crate/pdf-inspector/1.25.2/source/src/extractor/content_decode.rs) 第 13–20 行定义 1,000,000 个操作上限与传给 lopdf 的 64 MiB 页内容预算。后者不是返回缓冲区的精确字节上限：[lopdf `src/document.rs`](https://docs.rs/crate/lopdf/0.45.0/source/src/document.rs) 第 631–662 行按剩余预算解码各流，但第 659 行在检查之外为每个接受的流追加换行，因此返回内容可能超过预算值；predictor 中间分配也不直接受该值约束。

[pdf-inspector `src/extractor/content_stream.rs`](https://docs.rs/crate/pdf-inspector/1.25.2/source/src/extractor/content_stream.rs) 第 581–625 行在页内容读取失败或操作数超限时记录警告，然后返回 `Ok` 的空集合。调用者若只检查整体退出状态或最终字符串非空，可能把混合文档中缺失页面的结果当作完整提取。日志不是结构化的逐页完整性证据。

[AnyDoc `src/formats/pdf.rs`](https://docs.rs/crate/anydoc/0.2.4/source/src/formats/pdf.rs) 会复查被标记的 OCR 页面，仍需 OCR 时返回 `NeedsOcr`，并拒绝空 Markdown。这是有用的输出合同，但不消除上述分配路径，也不证明所有被跳过页面都会转化为调用者可见错误。

<a id="路线-a隔离通用解析器"></a>

## 三、路线 A：隔离通用解析器

沿用 ADR-0002 的监督器与一次性 worker 设计，使用安全打开后得到的有界字节，不把原始路径交给解析器。必须在解析前建立并验证平台资源、文件与网络访问边界，具备进程集合终止、截止时间、取消、有界 IPC 和失败清理。启动所需隔离失败则返回明确错误。

隔离只限制损害，不解决提取完整性：还需修复或封装上游的跳页/缺对象路径，使解析失败、预算超限、字体解码失败能以结构化错误传播。固定最小离线 features，不启用 OCR、模型下载或托管回退；每个平台分别验收，不能继承实验 runner 的安全结论。

此路线兼容范围更广，但当前严格隔离与逐页错误合同均未完成，不能据此宣称已经可以安全上线。

<a id="路线-b实现严格有界的-pdf-文本子集"></a>

## 四、路线 B：实现严格有界的 PDF 文本子集

若不能建立所需 worker 隔离，可另行实现小而明确的解析器，但这不是正则抽取或在通用加载器前搜索危险关键字。所有接受的输入都必须经过完整的子集语法验证，未知或含糊结构整体拒绝。

首版候选范围：传统 xref 表、受限页树与资源字典、简单标准字体、有限文本操作符、原始流或单层 Flate 且不带 predictor。加密、object streams、增量更新、自定义字体编码、Form XObjects 和未实现操作符均明确拒绝；具体支持集合需要实现前再精确定义。图像页可在不解码像素的前提下识别为需要 OCR，但不能把所有没有文本的页面都猜成扫描页。

必须在分配或扩展前检查：输入字节、词法 token、对象数量、字符串长度、嵌套深度、引用遍历与循环、页面数量、单流及累计解压字节、内容操作数、输出文本与最终 JSON 字节。长度和索引运算使用检查算术；重复引用也计入处理预算。页数超限整体失败，不截断后宣称完整。

此路线需要独立实现、评审和模糊测试，兼容性显著小于通用解析器。未完成这些工作前，不把它列为现有 PDF 能力。

<a id="两条路线共用的结果合同"></a>

## 五、两条路线共用的结果合同

- 报告实际解析页、请求页范围、是否完整及明确的 fidelity，例如 `stored_text_operator_order`。不承诺视觉阅读顺序、隐藏文本可见性、表格结构或版式保真。
- 扫描或图像页面无法提取文字时返回 `needs_ocr`，不自动联网。真正空白页只有在已确认其内容时才能视为空页成功。
- 字体映射、内容解码或预算失败返回相应错误，不能统一改称 OCR，也不能仅靠最终非空文本认定成功。
- 首版优先任一请求页失败就拒绝整份结果；若将来支持部分结果，必须有逐页失败状态和显式 `complete=false`，不能默认为成功。
- 输出长度检查是发布门槛，不替代解析期间的资源预算；CPU/取消保障也需独立说明。

<a id="后续验收清单尚未执行"></a>

## 六、后续验收清单（尚未执行）

- 单页/多页文本、精确页选择、超过页数边界、真实空白页、仅扫描页、文字与扫描混合文档。
- 损坏 xref/长度、深层对象与循环引用、重复引用、压缩膨胀、超大 predictor 参数、重复 Form、加密和不支持的编码。
- 每页失败传播、缺失对象、不完整内容、字体解码错误，不允许剩余文本掩盖跳页。
- 输入/解压/对象/操作数/输出限制的等于边界与超出一单位；完整 JSON 大小而非仅文本大小。
- 无网络回退、超时/取消、worker 崩溃与资源限制生效；对于子集路线则验证解析器的预算和拒绝路径。
- 真实文件兼容性、CJK/复杂文字、文本顺序、隐藏文本和 OCR 层分别验收，不从 ASCII 合成夹具推广质量结论。

这些是未来验收要求，不是已通过测试列表。本次只新增决策记录，没有新增生产依赖或 PDF 提取入口。
