# 原始 Milestone A–D 验收清单

<a id="基线后工作区增量pptx-图片引用2026-11-04-0606-utc"></a>

## 一、基线后工作区增量：PPTX 图片引用（2026-11-04 06:06 UTC）

在下述 05:59 本地文本子集基础上增加有限内部 PNG/JPEG 图片引用声明；保留未信任元数据，text 仅插入固定缺失内容标记。图片 MIME 只取声明，不验证图像载荷、不解码/导出/OCR；图片中的内容仍缺失。后文“图片拒绝”是早一轮工作区状态，新支持范围以[PPTX 契约](pptx-extraction.md)为准，不能宣称资源提取、完整图片支持或渲染已交付；最终提交/原生 CI 仍须补证。

<a id="基线后工作区增量pptx-本地文本子集2026-11-04-0559-utc"></a>

## 二、基线后工作区增量：PPTX 本地文本子集（2026-11-04 05:59 UTC）

当前工作区新增原生 `extract --format pptx`：按 presentation 关系页序返回局部段落/简单矩形表格和 slide 边界，保留空白/隐藏页。只读取幻灯片本地存储文字，明确不合并母版/版式/主题内容，不求解继承/可见性、不渲染；局部动态字段、图片/图表/媒体/对象、备注/批注、链接等超出子集并使整个提取失败。详见[PPTX 契约](pptx-extraction.md)。本次文档检查时 14 项 PPTX 核心测试、文档完整性检查已在 Linux 通过；尚未以此处记录确立最终提交或远端原生 CI 通过，后续须绑定实际提交补证。

此增量与 c30492e 已有的[DOCX 正文子集](docx-extraction.md)均为主产品原生受限读取，**不是 AnyDoc 引擎集成，也不是完整 DOCX/PPTX 提取或原始 B 阶段完成**。下方 202babd 的“DOCX/PPTX 提取不能列作主产品支持”，以及 c30492e 的 PPTX 缺口，均只描述对应历史提交，不能继续作为对当前子集能力的一概否定。AnyDoc 集成、广泛格式兼容、完整可见内容/资源提取及渲染仍未交付；新 slide 边界不等于图片/资源 manifest 或视觉页映射。

<a id="基线后进展有限转换输出与窄-verify2026-11-04"></a>

## 三、基线后进展：有限转换、输出与窄 verify（2026-11-04）

此节不改写下方 c30492e/202babd 历史判断。已提交至 `830d518` 的有界表格转换、产物 SHA-256 与实验性 Linux/Windows/macOS 不覆盖文件输出已进入主 CLI，具体平台限制和已验证提交见[输出契约](atomic-output.md)。因此旧基线中的 `conversions=[]`、无 convert、未集成文件输出，仅对其所列历史提交成立。

- **A 部分进展：** 有限转换的可选文件输出与产物摘要已有实现；不代表完整协议、所有平台/文件系统、故障恢复、隔离、超时和取消均验收。
- **C 部分进展：** CSV/TSV → HTML 与选定 XLSX 表 → CSV/TSV/HTML 是有界数据转换，不是原始八条 Office/PDF 转换/渲染路线的交付，也不具备视觉保真或通用语义质量结论。
- **D 工作区增量：** 新增只读 `verify --against` 的精确生成字节核对，直接比较完整字节与 EOF，成功为 0、不匹配为 6；不验证任意文件的格式有效性或视觉/语义等价。源/候选稳定性不受保证，匹配不代表 Office 兼容性。见[窄核对契约](architecture.md#十五确定性转换产物核对)。本次 verify 尚无独立提交/远端 CI 通过证据，先前平台输出的 CI 不覆盖该工作区修改。
- **仍未整体完成：** 原始 A–D；广泛文档读取、原始转换/渲染路线、扩展批量、MCP/Skill、OCR/媒体/PDF 重建、真实授权语料与兼容性质量、统一协议及发行门槛仍需验收。

<a id="增量审计2026-11-04提交-c30492e"></a>

## 四、增量审计：2026-11-04，提交 c30492e

**本次增量基线：`c30492e77af6b3f498cf101ee40b2ab57b360ebb`。** 以下结论只依据此已提交版本的源码、CLI 能力声明及契约，对照下方保留的 `202babd` 历史审计。后续提交、未提交的语料或代码均不计入；下方旧清单中“未交付哈希”“仅 CSV/TSV/XLSX”“暂无 sheet/range”等判断只对旧基线有效，以本节描述增量变化。

**CI 状态更新：2026-11-04 04:38 UTC，success。** 对应提交的 [GitHub Actions 运行 41774182204](https://github.com/xjfyt/FileForge/actions/runs/41774182204) 已完成，六个任务均成功：quality、Ubuntu/macOS/Windows 三个 workspace test、Linux 原子输出实验、Linux extraction supervisor 实验。这提供所运行 CI 环境的原生测试证据，不代表所有 OS/架构、真实复杂文档、发行包或产品隔离已验收。本次文档审计本身没有重新执行测试；实验 supervisor 的成功不表示它已接入主 CLI。

<a id="a-的变化输入哈希已有有限支持整体仍未完成"></a>

### 1、A 的变化：输入哈希已有有限支持，整体仍未完成

- [x] **支持：显式 `inspect FILE --sha256`。** 在 `--max-bytes` 上限内流式读取完整输入，报告 `input.sha256`、`input.bytes_hashed`；默认探测不自动做全文哈希。证据：`crates/fileforge-core/src/hash.rs`、`InspectOptions` / `inspect_with_options` 和 CLI 参数/能力声明。
- [ ] **部分：哈希覆盖与一致性。** 哈希是读取时观察到的字节，不是不可变快照；`hash_source_not_snapshot` 明确提示并发改写可造成探测、元数据与摘要不一致。它不是转换产物哈希，也没有替所有 extract/plan/batch 自动启用哈希。
- [ ] **仍缺：** 正式统一协议/JSON Schema 与消费者验收、扩展名 fallback 的明确实现、CLI 输出事务/临时工作目录集成、超时/取消/硬资源执行限制和所声明完整平台/架构的原生证据。上述 CI 已补充其实际运行环境的测试结果；独立 Linux 原子发布原语不变成完整输出工作流。

<a id="b-的变化增加-docx-正文与-xlsx-查询子集整体仍未完成"></a>

### 2、B 的变化：增加 DOCX 正文与 XLSX 查询子集，整体仍未完成

- [x] **支持（受限正文）：`extract --format docx`。** Transitional DOCX 的已存储段落、简单矩形表格按 XML 顺序输出 `blocks/text/markdown`；CLI 仍输出报告，不是 `--to md|text|json|html --out` 多格式导出。无图片/资源 manifest，无排版/可见性恢复；超出子集的正文结构或关系会令整个提取失败。证据：[DOCX 契约](docx-extraction.md)、`crates/fileforge-core/src/docx.rs` 及相关模块和 CLI 测试。
- [x] **支持（惰性元数据）：DOCX 正文超链接声明。** 保留显示文字、段落索引、UTF-8 字节范围、target/anchor 等，不访问目标、不检查目标协议是否安全、不解析书签，也不生成实时 Markdown 链接。目标可能含敏感信息，不能因提取成功就当作已净化内容或访问授权。
- [x] **支持（声明，不是最终标签）：DOCX 编号与主样式元数据。** 保留编号定义/实例/覆盖、主样式与默认编号声明、直接段落编号/样式引用；不计算有效继承、列表计数器、重启结果或可见编号/项目符号。缺失声明、显式清除和数值 0 保持区别；存在引用校验不等于还原有效格式。
- [x] **支持（返回结果筛选）：XLSX `--sheet`、`--sheet-index`、`--range`。** 名称精确且区分大小写，索引从 1 开始，区域为大写 A1 单格/矩形；未指定表时应用于各表。完整工作簿仍被解析，范围外必要公式锚点仅带公式而无值/样式，元数据可指向范围外；选择不是隐私或解析预算边界。
- [x] **支持（格式声明）：XLSX cell/base style 与自定义数字格式元数据。** 解析声明和索引并实施预算，不计算有效数字格式、继承、显示字符串、日期序列转换或打印布局。公式仍不计算，缓存新鲜度仍为 unknown。证据：[XLSX 契约](xlsx-extraction.md)、`crates/fileforge-core/src/xlsx.rs` 和 CLI 能力字段。
- [ ] **仍缺：** 完整 sheet/range/find/styles 查询合同中的 find 与有效样式等能力、AnyDoc 主产品集成、DOC/PPT/PPTX/XLS/XLSB/ODF/RTF/EPUB 广泛提取、PDF 正文/页数/OCR 页码、图片资产/manifest、通用多格式写出及隔离执行。DOCX 的有限 Markdown 字段不能替代原始 B 的全格式路线。
- [ ] **未验证：** 复杂 Word/Excel/WPS/LibreOffice 授权真实语料的完整度与兼容性、所有预算/恶意文件边界、CI 所覆盖环境之外的目标平台/架构原生运行。生成器烟测和合成包测试仅作为其具体子集证据，不是 Office 兼容性认证；本节不计入并行准备中的新语料。

<a id="cd-与共同验收门槛没有阶段完成变化"></a>

### 3、C、D 与共同验收门槛：没有阶段完成变化

- [ ] **C 仍未交付：** 主 CLI `conversions=[]`，无 convert/render；原始八条转换/渲染路线、页/slide 输出映射、产物尺寸/哈希、输出重开和质量验收未交付。DOCX 报告内 Markdown 字段不是原生转换/渲染管线。
- [ ] **D 仍未交付（基础 batch 子集保留）：** verify/--against、递归/glob/JSONL 批量工作流、MCP、Agent Skill、OCR、FFmpeg、PDF 重建及音视频缩略图尚缺。
- [ ] **共同门槛仍未整体通过：** 当前六项远端 CI 已通过，但真实授权语料/质量指标、未覆盖的平台/架构、完整测试门槛及发行材料仍须逐项补证。该运行成功不自动推导为 A–D 完成。

**增量结论：A、B 确有新增已提交功能，C、D 未交付，原始 A–D 仍无整体完成声明。** 下一步优先补 A 的协议/执行安全，继续限定并验证 B 的读取语义；按提交记录测试及失败结果，保持历史判断可追溯。

<a id="历史审计2026-11-04提交-202babd原文保留"></a>

## 五、历史审计：2026-11-04，提交 202babd（原文保留）

以下“当前”“未交付”和下一步建议均指旧基线，不否定上方新版本的已提交增量。旧链接可能随文档更新指向较新契约；重现旧证据时必须使用所列旧 SHA 查看文件。

<a id="来源基线与判定方式"></a>

## 六、来源、基线与判定方式

- 原始来源：《FileForge Agent 开发提示词》第 4–8 节（用户附件 `FileForge-Agent-Prompt(1).md`）及《FileForge 技术方案》第 10–12 节（用户附件 `FileForge-Technical-Plan(1).md`）。以原始 A–D 定义为准，不以历史 roadmap 的重命名降低要求。
- 审计日期：2026-11-04。代码证据固定为已提交版本 `202babdc529fca51d1dd6bd6985c66c945d096b1`。并行开发中的修改及其后续提交不在此次验收内，尤其不能把后续 XLSX 样式工作计入此基线。
- 本清单是源码、既有测试与 POC 记录对照，不声称本轮重新执行了全部测试。测试文件存在、CI 配置存在、交叉编译成功均不等于对应平台原生验收通过。
- **支持**：基线中有明确的有限实现；仅表示所列范围，不等于整个阶段验收通过。**部分**：只覆盖原要求的一部分。**未交付**：主 CLI/产品没有该能力。**阻塞**：推进或验收依赖尚缺的引擎、输出执行、安全或质量前提，并非声称存在外部权限故障。**未验证**：缺少对应范围的执行证据。
- 后续验收须记录新提交 SHA、命令、平台、退出码、测试结果及可复核产物；本页不会随工作区或 HEAD 变化自动成为新版本验收报告。

<a id="基线之后的实现提示非新验收结论"></a>

## 七、基线之后的实现提示（非新验收结论）

当前工作区新增的 DOCX 已存储正文子集由[独立契约](docx-extraction.md)说明，不属于下文固定 SHA 的验收。它不是可见文本、完整 Office 提取或 AnyDoc 引擎集成，也不使 B 阶段整体完成；须在最终提交上另记测试与平台证据。

<a id="acli-骨架与协议--部分未整体通过"></a>

## 八、A：CLI 骨架与协议 — 部分，未整体通过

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

<a id="b文档读取--部分未整体通过"></a>

## 九、B：文档读取 — 部分，未整体通过

- [ ] **部分：文档提取。** 主 CLI 只有显式 `extract --format csv|tsv|xlsx` 的有界结构化读取，不是原要求的 Office/ODF/RTF/EPUB/CSV → Markdown 全套。
- [ ] **未交付/阻塞：AnyDoc 产品集成。** AnyDoc 的独立 Rust/其他候选 POC 有记录，但主 workspace/CLI 未集成该引擎。DOC、DOCX、PPT、PPTX、XLS、XLSB、ODT、ODS、ODP、RTF、EPUB 的提取不能列作主产品支持。见 [AnyDoc Rust POC](anydoc-rust-poc.md)、[POC 结果](poc-results.md)。
- [ ] **未交付：图片资源导出、manifest、PPT slide 边界输出。** 独立 POC 的文本或 marker 不能替代产品资源导出及页/slide 映射。
- [ ] **未交付：纯 Rust PDF 文本、页数、类型及需 OCR 页码。** inspect 的 PDF magic 识别不是 PDF 解析或文本提取。
- [ ] **部分：结构化 Excel API。** XLSX 子集已有 sheets、稀疏单元格、stored values、公式与缓存、共享/数组公式元数据、合并范围元数据；不计算、不翻译共享公式、不物化缺失单元格。基线仅保留 style_index，不解析完整样式/数字显示格式；未提供完整 sheet/range/find/styles 查询 API。后续样式提交须另行验收。见 [XLSX 契约](xlsx-extraction.md)。
- [ ] **部分：extract 输出合同。** 已有 JSON 与有限人类可读摘要；无原要求的 `--to md|text|json|html` 和 `--out` 产品输出工作流。
- [ ] **部分：资源预算。** CSV/TSV 输入/行列/字段/JSON 上限及 XLSX 输入/ZIP 解压/XML/单元格/文本等限制已有；尚无通用文档页数、图片解码像素预算与隔离执行。详见 [CSV/TSV 契约](delimited-extraction.md)、[XLSX 契约](xlsx-extraction.md)。
- [ ] **未验证：授权真实 Office/PDF 语料、完整提取率、对象/页数保留与跨平台运行。** 合成包测试只覆盖声明的子集和负例，不是 Office 兼容性认证。

B 验收下一步：先明确引擎/许可证/资源约束与输出协议，按格式接入真实提取；为未支持对象保留 warnings/losses。已有子集进展不能替代其余要求。

<a id="c原生转换与渲染--未交付"></a>

## 十、C：原生转换与渲染 — 未交付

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

<a id="d质量agent-生态与扩展--未交付有基础-batch-子集"></a>

## 十一、D：质量、Agent 生态与扩展 — 未交付（有基础 batch 子集）

- [ ] **未交付：verify。** 无产物重新解析、页数/页图/manifest 检查及 `--against` 源文件对照命令。
- [ ] **部分：batch。** 已有显式列表、有界并发、顺序稳定结果与单项失败记录；无递归、内置 glob、转换路由、JSONL 与完整批处理输出工作流。
- [ ] **未交付：MCP stdio feature / serve mcp。**
- [ ] **未交付：Agent Skill 与 references。** 原要求 `skills/fileforge/SKILL.md` 不在基线仓库。
- [ ] **未交付：optional OCR、中文模型评估与独立分发、SHA256 与许可证 notice。** PDF 前缀识别及 POC 的 NeedsOCR 结果不是 OCR 产品能力。
- [ ] **未交付：optional FFmpeg backend。**
- [ ] **未交付：PDF → DOCX/PPTX partial/lossy 重建。**
- [ ] **未交付：音视频元数据与缩略图。**

**阻塞条件：** verify 与扩展 batch 依赖实际输出管线；OCR/媒体需单独的引擎、资源、进程、安全及许可证验收。MCP/Skill 可独立推进但必须只暴露真实能力，不能用规划中的路由充当已支持工具。

<a id="所有阶段共同的交付门槛"></a>

## 十二、所有阶段共同的交付门槛

- [ ] 每次里程碑提交前记录 fmt、clippy、workspace tests 的实际结果；版本与被测代码对应。
- [ ] 对已声明支持格式建立授权真实样本与 golden corpus；追踪文本完整度、页/slide/Sheet、对象保留、公式状态、重开、资源指标及 warnings/losses 准确度。
- [ ] 完成适用的 unit/integration/roundtrip/fuzz smoke/CLI contract/security tests；不存在的转换功能不能以跳过其测试作为通过。
- [ ] Windows/macOS/Linux 所声明架构原生执行与发行包验证；未覆盖平台明确标为未验证。
- [ ] 原要求的 CHANGELOG、UPSTREAMS、known limitations、usage/examples/JSON schema、第三方许可与发行材料持续维护。现有 `docs/upstreams.md`、风险及格式矩阵有价值，但不能自动视为整套发行材料已完成。

结论：此基线是有界只读检查与表格读取子集，附带独立引擎 POC 和 Linux 原子发布实验；**原始 A–D 无一可声明整体完成**。后续提交可逐项解除缺口，必须保留范围和证据，不能通过改写里程碑名称达成“完成”。
