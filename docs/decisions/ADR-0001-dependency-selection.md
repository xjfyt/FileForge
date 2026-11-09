# ADR-0001：分离内容提取与保真渲染，暂不接入通用转换引擎

- 日期：2026-11-04
- 状态：当前工程边界已采用；后续依赖选择为有条件建议，尚未集成
- 证据：[上游审计](../upstreams.md)、[POC 报告](../poc-results.md) 与独立 fileforge-poc 实验材料

<a id="背景"></a>

## 一、背景

FileForge 目标是离线、多平台 Rust 文档处理 CLI。上游的“支持某格式”可能只是文本提取、模型读写或可生成文件，不代表视觉保真。当前工程只提供受限只读探测与规划，没有转换执行器。跨平台产品目标也不等于当前代码已具备所有平台的安全路径实现。

POC 中 AnyDoc/office_oxide 的内容提取可用性初步成立；libreoffice-pure 即便生成有效文件，仍有 CJK 丢失、幻灯片布局重叠、段落丢失和公式语义差异。不能用退出码 0 或文件存在来验收渲染。

<a id="决策"></a>

## 二、决策

1. 当前不把任何候选加入 FileForge 的运行依赖，不发布转换或保真承诺。现有 capabilities/plan 的诚实边界保持不变。
2. 下一步优先试接 **AnyDoc 0.2.4 的内容 → Markdown** 窄范围 adapter；office_oxide 0.1.16 作为 Office 专项对照/备选。选型不意味着接受它们所有格式或所有未来版本。
3. **内容提取、结构化编辑、视觉渲染是独立能力**，按 engine/version/input/target 注册，并分别记录未知、丢失和错误。提取到文本不允许自动升级为“高保真转换”。
4. **不选择 libreoffice-pure 0.5.8 为默认渲染器**。保留它用于实验对照；只有修复具体问题并通过回归后才能重新评估。Storytold 组件与专用 PDF 引擎待独立验证，暂无默认纯 Rust Office 渲染方案。
5. officekit 保留为 OOXML 校验/结构操作候选；先解决构建资源与 Rust 1.98 要求，不把内部 Binary 或 OOXML 类别转换误称传统 Office 二进制转换。
6. OfficeCLI-rust 用作工作流设计参考；默认外部 LibreOffice 与“纯 Rust、无外部运行依赖”的目标不同，不能静默作为 fallback。若未来允许外部引擎，应显式 opt-in、声明安装/进程边界，并另立 ADR。
7. 不整体复制 Storytold 应用 workspace。若选内部 crate，固定提交和 fork/patch 来源，隔离 GUI、更新检查及网络依赖，再验证 headless API 和许可证。

<a id="接入门槛"></a>

## 三、接入门槛

- 固定版本、来源与 checksums，提交 Cargo.lock；按最小 features 构建。完成传递依赖许可证/NOTICE/SBOM 与安全通告检查。
- Rust adapter 实测，不仅 Python binding smoke test；为 Linux/macOS/Windows 分别验证编译和执行，明确 MSRV，不能从上游声明直接继承已支持结论。
- 输入包含真实文件及合成回归：CJK/复杂文字、字体缺失、表格/合并单元格、母版/主题、页眉页脚、分页、图表、图片、公式缓存/重算、legacy 格式；记录格式与特性边界。
- 负例涵盖损坏 ZIP/OLE/PDF、压缩炸弹、超大页图、加密文档、扫描 PDF、外部链接、超时、取消和磁盘满。输入大小上限不能代替解压/内存/CPU 预算。
- 输出临时区、冲突策略、原子提交、安全路径策略及失败清理先于真实转换发布；不得覆盖源文件。明确网络禁用，无 hosted OCR 自动回退。
- 内容路线验收结构和语义；渲染路线除结构校验，还需可重复字体配置、页面/幻灯片几何、文本完整性与视觉对照。所有损失进入报告。

<a id="后果与未决项"></a>

## 四、后果与未决项

短期功能少于宣传式全格式转换器，但避免把数据丢失隐藏在成功响应中。内容提取可以先行，版式渲染继续独立研发/选型。维护多个窄 adapter 会增加测试成本，却允许替换上游而不改变 CLI 报告契约。

本 ADR 不宣称已经通过许可证全量扫描、跨平台 CI、MSRV 实测或生产语料验收。更换候选版本、启用网络/OCR、引入外部进程、扩大格式或保真等级时需重新记录证据和决策。

<a id="兼容策略补充"></a>

## 五、补充（2026-11-09）：显式兼容策略不改变本决策

真实语料验收发现严格子集对 Office/WPS 附带的非正文元数据整体失败。新增的
`--ooxml-compatibility lossy` **不是**新的转换引擎，也**不是**静默 fallback：

- 不新增运行依赖，不引入外部进程、网络、OCR 或渲染。
- 只省略已声明且不含正文文本的结构；含正文的未知结构仍整体失败。
- 每一类省略进入 `report.losses`，成功结果降级为 `fidelity=lossy_partial_content`
  并附 `ooxml_compatibility_policy` 警告；外部关系目标从不 fetch。
- ZIP 元数据、CRC、宏/VBA、路径越界、XML 与输入预算等安全检查不放宽。
- library `Policy::new()` 仍默认 `strict`；CLI 默认值改变属于显式、可关闭的准入策略。

因此本 ADR 第 1、3、6 条继续有效。契约与借鉴来源见
[OOXML 兼容策略](../ooxml-compatibility.md) 与 [上游审计 §六](../upstreams.md#设计借鉴非运行依赖)。
