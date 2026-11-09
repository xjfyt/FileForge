# 上游选型审计

审计日期：2026-11-04。范围：离线 Rust CLI 的文档内容提取与渲染候选。**当前 FileForge 没有接入下列引擎。** 本文是选型材料，不是全依赖许可证合规证明、兼容性认证或生产性能基准。

<a id="证据口径"></a>

## 一、证据口径

- 下表的 `main` 指审计时读取的官方仓库清单，不是已锁定提交，也不保证等于发行版本。网页缓存可能滞后；正式接入前必须固定 release/commit、校验包哈希并保存完整依赖图。
- `rust-version` 是上游声明，不代表本项目已在该最低版本构建成功。未声明时不能从 edition 推定完整依赖树的 MSRV。
- 实测版本来自官方注册表包，独立 POC 使用 Python bindings 或 Rust CLI；这不证明 Rust adapter、Windows/macOS 或完整质量回归已经通过。
- 维护信号只采用可见版本、源码结构及发布包；没有完成逐提交响应时间、贡献者集中度或安全响应 SLA 审计。不以星数、README 的速度或“100%”宣传作为验收。

<a id="候选清单"></a>

## 二、候选清单

| 上游 | 核查版本/来源 | 代码许可证 | 声明 MSRV | 适合的范围与结论 |
| --- | --- | --- | --- | --- |
| [WordCraft](https://github.com/storytold/wordcraft) | main manifest 0.15.0 | MIT OR Apache-2.0 | 1.95 | Word 风格完整应用；优先研究其解析、文本布局与导出组件，不整体依赖桌面应用。未构建/未验收。 |
| [GridCraft](https://github.com/storytold/gridcraft) | main manifest 0.16.0 | MIT OR Apache-2.0 | 1.95 | 表格应用；公式与分页需单独测试，不能等同 Excel。未构建/未验收。 |
| [DeckCraft](https://github.com/storytold/deckcraft) | main manifest 0.15.0 | MIT OR Apache-2.0 | 1.95 | 演示应用；母版、主题、占位符继承与字体是必要验收项。未构建/未验收。 |
| [PdfCraft](https://github.com/storytold/pdfcraft) | main manifest 0.18.0 | MIT OR Apache-2.0 | 1.95 | PDF 读写、渲染应用；有 Hayro/lopdf 等本地 patch，不能假设直接使用上游同名版本行为相同。未构建/未验收。 |
| [AnyDoc](https://github.com/firecrawl/anydoc) | 0.2.4，官方 PyPI binding POC；main manifest 同版本 | MIT | 1.88 | 多格式内容转 Markdown 的首选试接候选，不是版式转换器；扫描 PDF 需要 OCR。 |
| [OfficeCLI-rust](https://github.com/RainLib/OfficeCli-rust) | 读取到 workspace 0.1.15；不是已执行 release | Apache-2.0 | 所读根清单未声明 | CLI/DOM/批处理接口参考。README 的默认转换引擎是外部 LibreOffice；不能将整个产品称为无外部依赖转换方案。 |
| [office_oxide](https://github.com/yfedoseev/office_oxide) | 0.1.16 官方 PyPI binding POC；main manifest 同版本 | MIT OR Apache-2.0 | 1.88 | Office 六格式内容提取与结构操作候选；不支持 PDF，不是页面渲染器。作为对照和后续定向适配候选。 |
| [officekit](https://github.com/tixena/officekit) | 官方 registry officekit/officekit-cli 0.1.1 | MIT | 1.98 | OOXML 类型树、读写与校验，Transitional/Strict 转换；不是通用 PDF/PNG 渲染器。首次 CLI 构建遇 SIGKILL；重试状态见 POC 报告，本审计尚无运行通过证据。 |
| [libreoffice-rs / libreoffice-pure](https://github.com/clark-labs-inc/libreoffice-rs) | 实测 crates.io libreoffice-pure 0.5.8；所读 main workspace 为 0.5.3 | MIT | 1.88 | 纯 Rust 多格式实验候选；独立 POC 已发现关键渲染损失，不选为默认生产渲染器。不是 The Document Foundation LibreOffice。 |

清单来源：[WordCraft Cargo.toml](https://raw.githubusercontent.com/storytold/wordcraft/main/Cargo.toml)、[GridCraft Cargo.toml](https://raw.githubusercontent.com/storytold/gridcraft/main/Cargo.toml)、[DeckCraft Cargo.toml](https://raw.githubusercontent.com/storytold/deckcraft/main/Cargo.toml)、[PdfCraft Cargo.toml](https://raw.githubusercontent.com/storytold/pdfcraft/main/Cargo.toml)、[AnyDoc Cargo.toml](https://raw.githubusercontent.com/firecrawl/anydoc/main/Cargo.toml)、[OfficeCLI Cargo.toml](https://raw.githubusercontent.com/RainLib/OfficeCli-rust/main/Cargo.toml)、[office_oxide Cargo.toml](https://raw.githubusercontent.com/yfedoseev/office_oxide/main/Cargo.toml)、[officekit 0.1.1 源码](https://docs.rs/crate/officekit/0.1.1/source/)、[libreoffice-pure 0.5.8 源码](https://docs.rs/crate/libreoffice-pure/0.5.8/source/)。officekit 与 libreoffice-pure 的版本/MSRV 也直接核查了 POC Cargo registry 内的发布包 Cargo.toml。

<a id="集成与维护风险"></a>

## 三、集成与维护风险

Storytold 四项目均为多 crate 应用 workspace，有 CLI、GUI 与共享库边界，但稳定独立库 API 尚未在此验证。WordCraft/DeckCraft 使用固定 git revision 的 craft-libs，并 patch Krilla；四项目还涉及 egui fork，PdfCraft 有 vendored Hayro/lopdf/render patch。把内部 crate 拆出来不等于只增加一个 crates.io 依赖。应锁定完整来源、测试 headless 构建，并排除应用更新检查/网络功能。上述清单可直接核实这些依赖；本审计没有执行这些仓库的软件。

AnyDoc 与 office_oxide 有官方注册表包、语言绑定与版本化源码，可先做窄范围 adapter。AnyDoc 的清单包含 pdf-inspector；office_oxide 默认 features 为空，可避免 Python/WASM/mmap/parallel/default-password 等非必要特性。这仍不构成安全审计或“零依赖”证明。

OfficeCLI 所读清单的 repository 字段指向不同地址，与实际 RainLib 来源不一致；README、根清单及发布包必须重新对齐再接入。注册表 `officecli` 0.1.2 指向 Boos4721/officecli-rs，`wordcraft` 0.1.2 是另一文本分析项目，均不可代替本次指定仓库。

<a id="poc-结论"></a>

## 四、POC 结论

可随仓库阅读的摘要见 [POC 报告](poc-results.md)。独立 POC 原始材料在交付工作区 `fileforge-poc/`：README、生成/执行脚本、`extraction-results.json`、`libreoffice-results.json`、`edge-results.json`、输入输出与 LibreOffice 参考图。若单独发布此仓库，应另附这些材料，不能将本节当作完整可复现实验包。

- AnyDoc 0.2.4 的 DOCX/PPTX/XLSX/PDF/DOC/PPT/XLS → MD 七条合成样本通过 marker 检查；扫描 PDF 返回 NeedsOcrError，损坏 DOCX 返回 MalformedError。没有开启 hosted OCR。
- office_oxide 0.1.16 的六种 Office 格式通过相同基础提取检查；PDF 被拒绝。两者均把未缓存的 XLSX 公式结果留空；LibreOffice 已重算的 XLS 可提取 49。不能宣称它们已经重算公式。
- libreoffice-pure 0.5.8 生成了可解析 PDF/PNG 等产物，但 DOCX PNG 将小写绘成大写位图且 CJK 方框；PPTX PDF/PNG 将继承布局的标题/正文挤到左上、改变宽高比，PDF 丢失第二正文段落。相同输入的系统 LibreOffice 参考输出正常。
- 源码佐证：该发布依赖的 lo_core 0.5.5 `src/raster.rs` 使用 5×7 glyph、ASCII uppercase 与未知字符方框回退。问题不能仅归因于机器缺字体。XLSX CSV 输出公式文本，HTML/PDF 则算出 49，路由语义不一致。
- officekit-cli 0.1.1 首次安装编译被 SIGKILL 中断；截至本审计只完成源码范围检查，后续重试以 POC 报告为准。其 Binary 是内部模型，不是 DOC/XLS/PPT；Word 可到 Markdown，不代表 Excel/PowerPoint 到 Markdown。

这些是小型合成 smoke tests，非真实办公语料覆盖、跨平台认证或性能排名。JSON 中 PASS_BASIC 仅表示结构/marker 通过，不能覆盖已发现的视觉失败。

<a id="许可证与发布门槛"></a>

## 五、许可证与发布门槛

这是工程许可证盘点，不是法律意见。仓库顶层宽松许可证不覆盖所有依赖、字体、图标、样本和商标。

- MIT 代码复制/分发保留版权与许可文本；Apache-2.0 分发应保留许可证、适用 NOTICE/归属与修改标记。双许可项目记录实际选择，不把第三方来源统一重标为 FileForge 原创。参考 [AnyDoc LICENSE](https://raw.githubusercontent.com/firecrawl/anydoc/main/LICENSE)、[OfficeCLI LICENSE](https://raw.githubusercontent.com/RainLib/OfficeCli-rust/main/LICENSE)。
- officekit 发布包含 Tixena 的 LICENSE 与 .NET Foundation 的 LICENSE-OPEN-XML-SDK，两份归属都应保留。libreoffice-pure 0.5.8 发布目录未见单独 LICENSE 文件；接入前补齐对应来源许可材料，不能仅依赖 Cargo license 字段。[官方许可](https://raw.githubusercontent.com/clark-labs-inc/libreoffice-rs/main/LICENSE)。
- office_oxide 的代码许可与名称/Logo 商标分开；可准确注明使用该库，不应将修改版产品冒充官方。[商标政策](https://github.com/yfedoseev/office_oxide/blob/main/TRADEMARKS.md)。
- 正式引入前生成锁定依赖树/SBOM、完整第三方 notices，逐个核对非标准/未知许可证与 git/vendor 来源；字体要检查再分发和 PDF 嵌入许可。当前没有完成全传递依赖、RustSec、恶意文件或供应链审计。
- 每个拟支持平台验证 clean build、选定 MSRV 与实际运行；离线运行测试必须断网，构建时下载与运行时联网分开声明。

<a id="设计借鉴非运行依赖"></a>

## 六、设计借鉴（非运行依赖）

2026-11-09 的真实语料兼容改造参考了同机 `../MiWork` 工程与上述上游的**设计**，
没有复制代码、没有新增 crate 依赖、没有把任何候选接入运行链路：

| 来源 | 位置 | 借鉴内容 | FileForge 落地 |
| --- | --- | --- | --- |
| MiWork | `crates/miwork-types/src/artifacts.rs` | `is_office_lock_sidecar()` 的 `~$` / `.~$` / `.~lock.` / `~wrl` / `.~中文.docx` 识别 | `crates/fileforge-core/src/file_filter.rs` 的锁文件规则 |
| MiWork | `crates/miwork-kb-graph/src/ignore.rs` | 临时后缀与系统元数据文件清单 | 同一模块的 `TEMP_SUFFIXES` / `SYSTEM_NAMES` |
| MiWork / AnyDoc | `crates/anydoc/src/package/limits.rs` | 单 entry / 总解压 / entry 数 / XML 深度与节点分别设限 | `ooxml_compat.rs` 的有界上限；XML 深度与节点仍由 `xlsx::xml()` 控制 |
| MiWork | `crates/miwork-agent-runtime/src/ooxml_zip.rs` | 包内 XML 部件重写的思路 | 只在**内存中的 XML part** 归一化，源文件与 ZIP 字节不变 |
| 本文件第二节候选 | AnyDoc / office_oxide / officekit | 「包准入 → 必需部件校验 → 扩展处理」分层 | 保持分层，不把扩展处理混入解析器白名单 |

这次改造解决的是「严格子集对真实元数据整体失败」，不是引入通用转换引擎；
因此 [ADR-0001](decisions/ADR-0001-dependency-selection.md) 的「不静默 fallback」仍然成立：
所有省略都进入 `report.losses` 并降级 `fidelity`，`strict` 仍是 library 默认。
完整契约见 [OOXML 兼容策略](ooxml-compatibility.md)。

本节不是对 MiWork 的兼容性认证、许可证审查或代码溯源证明；MiWork 是本地参考工程，
不在 FileForge 的依赖图中。

最终决策见 [ADR-0001](decisions/ADR-0001-dependency-selection.md)。
