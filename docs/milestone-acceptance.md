# 原始 Milestone A–D 验收清单

## 来源、基线与判定方式

- 原始来源：《FileForge Agent 开发提示词》第 4–8 节（用户附件 `FileForge-Agent-Prompt(1).md`）及《FileForge 技术方案》第 10–12 节（用户附件 `FileForge-Technical-Plan(1).md`）。以原始 A–D 定义为准，不以历史 roadmap 的重命名降低要求。
- 审计日期：2026-11-04。代码证据固定为已提交版本 `202babdc529fca51d1dd6bd6985c66c945d096b1`。并行开发中的修改及其后续提交不在此次验收内，尤其不能把后续 XLSX 样式工作计入此基线。
- 本清单是源码、既有测试与 POC 记录对照，不声称本轮重新执行了全部测试。测试文件存在、CI 配置存在、交叉编译成功均不等于对应平台原生验收通过。
- **支持**：基线中有明确的有限实现；仅表示所列范围，不等于整个阶段验收通过。**部分**：只覆盖原要求的一部分。**未交付**：主 CLI/产品没有该能力。**阻塞**：推进或验收依赖尚缺的引擎、输出执行、安全或质量前提，并非声称存在外部权限故障。**未验证**：缺少对应范围的执行证据。
- 后续验收须记录新提交 SHA、命令、平台、退出码、测试结果及可复核产物；本页不会随工作区或 HEAD 变化自动成为新版本验收报告。

## 基线之后的实现提示（非新验收结论）

当前工作区新增的 DOCX 已存储正文子集由[独立契约](docx-extraction.md)说明，不属于下文固定 SHA 的验收。它不是可见文本、完整 Office 提取或 AnyDoc 引擎集成，也不使 B 阶段整体完成；须在最终提交上另记测试与平台证据。

## A：CLI 骨架与协议 — 部分，未整体通过

- [x] **支持：Rust workspace 与 fileforge binary、clap、help/version/capabilities/formats。** 证据：`Cargo.toml`、`crates/fileforge-cli/src/main.rs`、`crates/fileforge-cli/tests/cli.rs`。
- [ ] **部分：统一 request/report/diagnostic/error schema。** core 有版本化报告、job_id、状态、input/outputs、engine/fidelity、warnings/losses、诊断、耗时及退出码；正式 JSON Schema、完整统一请求协议与消费者兼容性验收尚缺。见 `crates/fileforge-core/src/lib.rs`、[架构](architecture.md)。
- [x] **支持（现有命令范围）：JSON stdout 与诊断分离。** CLI 有输出及参数错误契约测试；不代表尚不存在的 convert/render/verify/MCP 已满足此契约。
- [ ] **部分：content-first detect 与扩展名 fallback。** 前缀和有界 ZIP 元数据/OOXML 家族候选识别已实现；未知内容保持 unknown，未实现原要求的扩展名 fallback。家族候选不等于完整文件验证。
- [ ] **未交付：文件哈希。** 当前报告不提供输入/产物哈希；不能将 ZIP CRC 元数据一致性或 XLSX payload CRC 当作文件哈希。
- [ ] **部分：原子写入、临时目录、root sandbox。** 输入根目录约束及安全打开已有；`output::OutputRoot` 是独立 Linux 原子发布原语，尚未接入 CLI，不是跨平台输出事务、临时工作目录生命周期或多文件事务。支持受内核/文件系统限制，见 [原子输出契约](atomic-output.md)。
- [x] **支持（只读范围）：inspect、plan、基本 batch。** plan 对有效输入仍返回 unsupported/no_conversion_engine；batch 只处理显式路径列表、有界并发、顺序稳定报告和部分失败，不转换文件。
- [ ] **部分/未验证：Windows/macOS/Linux CI。** 三平台配置在 `.github/workflows/ci.yml`；此次未核验对应提交远端原生 CI 运行。不能把配置、Linux 结果或交叉编译视为所有平台通过。
- [ ] **跨阶段安全缺口：超时、取消、硬内存限制及输出执行生命周期未交付。** 原提示词第 5–6 节要求这些契约；不因 A 标题是“骨架”就豁免后续执行安全。

A 验收下一步：补哈希和正式协议、明确 fallback 安全语义、集成有预算与失败恢复的输出工作流，再在所声明平台验证。Linux 原语通过不替代 CLI 和其他平台验收。

## B：文档读取 — 部分，未整体通过

- [ ] **部分：文档提取。** 主 CLI 只有显式 `extract --format csv|tsv|xlsx` 的有界结构化读取，不是原要求的 Office/ODF/RTF/EPUB/CSV → Markdown 全套。
- [ ] **未交付/阻塞：AnyDoc 产品集成。** AnyDoc 的独立 Rust/其他候选 POC 有记录，但主 workspace/CLI 未集成该引擎。DOC、DOCX、PPT、PPTX、XLS、XLSB、ODT、ODS、ODP、RTF、EPUB 的提取不能列作主产品支持。见 [AnyDoc Rust POC](anydoc-rust-poc.md)、[POC 结果](poc-results.md)。
- [ ] **未交付：图片资源导出、manifest、PPT slide 边界输出。** 独立 POC 的文本或 marker 不能替代产品资源导出及页/slide 映射。
- [ ] **未交付：纯 Rust PDF 文本、页数、类型及需 OCR 页码。** inspect 的 PDF magic 识别不是 PDF 解析或文本提取。
- [ ] **部分：结构化 Excel API。** XLSX 子集已有 sheets、稀疏单元格、stored values、公式与缓存、共享/数组公式元数据、合并范围元数据；不计算、不翻译共享公式、不物化缺失单元格。基线仅保留 style_index，不解析完整样式/数字显示格式；未提供完整 sheet/range/find/styles 查询 API。后续样式提交须另行验收。见 [XLSX 契约](xlsx-extraction.md)。
- [ ] **部分：extract 输出合同。** 已有 JSON 与有限人类可读摘要；无原要求的 `--to md|text|json|html` 和 `--out` 产品输出工作流。
- [ ] **部分：资源预算。** CSV/TSV 输入/行列/字段/JSON 上限及 XLSX 输入/ZIP 解压/XML/单元格/文本等限制已有；尚无通用文档页数、图片解码像素预算与隔离执行。详见 [CSV/TSV 契约](delimited-extraction.md)、[XLSX 契约](xlsx-extraction.md)。
- [ ] **未验证：授权真实 Office/PDF 语料、完整提取率、对象/页数保留与跨平台运行。** 合成包测试只覆盖声明的子集和负例，不是 Office 兼容性认证。

B 验收下一步：先明确引擎/许可证/资源约束与输出协议，按格式接入真实提取；为未支持对象保留 warnings/losses。已有子集进展不能替代其余要求。

## C：原生转换与渲染 — 未交付

以下八条原始优先路线在主 CLI 中均未交付；`conversions=[]`，没有 convert/render 命令。外部独立 POC 是候选证据，不是支持声明。

- [ ] PPTX → PNG/JPEG，按 slide、scale、透明背景、指定 slides。
- [ ] PPTX → PDF。
- [ ] DOCX → PDF/PNG。
- [ ] XLSX → CSV/TSV/HTML。
- [ ] XLSX → PDF/Sheet images（打印布局）。
- [ ] PDF → PNG/JPEG/TIFF。
- [ ] Markdown/HTML → PDF。
- [ ] DOC/PPT/XLS → Markdown；旧格式写入新格式属后续能力。
- [ ] 每个结果的 engine、fidelity、warnings/losses、source page/slide map、输出尺寸与哈希。

**阻塞条件：** 合格引擎集成、输出目录/冲突/事务策略、预算/超时/取消、独立重开验证和真实文件质量证据尚缺。POC 已发现 CJK、继承布局、段落丢失、宽高比和公式结果问题；可解析或非空输出不能覆盖这些质量失败，见 [POC 结果](poc-results.md)。

**未验证：** 上述路线的主产品端到端执行、保真度、失败/取消/磁盘满/已有输出保护、页数与资源映射、真实语料和多平台测试。

## D：质量、Agent 生态与扩展 — 未交付（有基础 batch 子集）

- [ ] **未交付：verify。** 无产物重新解析、页数/页图/manifest 检查及 `--against` 源文件对照命令。
- [ ] **部分：batch。** 已有显式列表、有界并发、顺序稳定结果与单项失败记录；无递归、内置 glob、转换路由、JSONL 与完整批处理输出工作流。
- [ ] **未交付：MCP stdio feature / serve mcp。**
- [ ] **未交付：Agent Skill 与 references。** 原要求 `skills/fileforge/SKILL.md` 不在基线仓库。
- [ ] **未交付：optional OCR、中文模型评估与独立分发、SHA256 与许可证 notice。** PDF 前缀识别及 POC 的 NeedsOCR 结果不是 OCR 产品能力。
- [ ] **未交付：optional FFmpeg backend。**
- [ ] **未交付：PDF → DOCX/PPTX partial/lossy 重建。**
- [ ] **未交付：音视频元数据与缩略图。**

**阻塞条件：** verify 与扩展 batch 依赖实际输出管线；OCR/媒体需单独的引擎、资源、进程、安全及许可证验收。MCP/Skill 可独立推进但必须只暴露真实能力，不能用规划中的路由充当已支持工具。

## 所有阶段共同的交付门槛

- [ ] 每次里程碑提交前记录 fmt、clippy、workspace tests 的实际结果；版本与被测代码对应。
- [ ] 对已声明支持格式建立授权真实样本与 golden corpus；追踪文本完整度、页/slide/Sheet、对象保留、公式状态、重开、资源指标及 warnings/losses 准确度。
- [ ] 完成适用的 unit/integration/roundtrip/fuzz smoke/CLI contract/security tests；不存在的转换功能不能以跳过其测试作为通过。
- [ ] Windows/macOS/Linux 所声明架构原生执行与发行包验证；未覆盖平台明确标为未验证。
- [ ] 原要求的 CHANGELOG、UPSTREAMS、known limitations、usage/examples/JSON schema、第三方许可与发行材料持续维护。现有 `docs/upstreams.md`、风险及格式矩阵有价值，但不能自动视为整套发行材料已完成。

结论：此基线是有界只读检查与表格读取子集，附带独立引擎 POC 和 Linux 原子发布实验；**原始 A–D 无一可声明整体完成**。后续提交可逐项解除缺口，必须保留范围和证据，不能通过改写里程碑名称达成“完成”。
