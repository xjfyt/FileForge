# OOXML 兼容策略与临时文件自动排除

本文是 `--ooxml-compatibility`、`--include-transient`、`report.losses` 与
`fidelity=lossy_partial_content` 的契约说明。适用于 `extract --format docx|xlsx|pptx`
及所有复用这些提取器的 `convert` 路线和 DOCX/PPTX `extract-image` 原始图片导出；[容器探测](container-inspection.md)的
`inspect` 行为不在本文范围内。

<a id="背景"></a>

## 一、背景

FileForge 的 DOCX/XLSX/PPTX 提取器实现的是**严格子集**：任何越出白名单的元素、
关系或结构都会让整个提取失败，不返回部分内容。这是 [ADR-0001](decisions/ADR-0001-dependency-selection.md)
「避免把数据丢失隐藏在成功响应中」的直接结果。

真实 Office / WPS 语料却普遍带有与正文无关的部件：`mc:AlternateContent`、`extLst`、
`customXml`、`notesMasterIdLst`、外部超链接关系、图表、VML 文本框、WPS「expanded」
遗留 slide 部件等。第一次发布验收中 16 份真实 DOCX/XLSX/PPTX 提取成功 0 份，
其中大多数不是文件损坏，而是这类元数据触发了整体拒绝。

本次改造**没有**把严格子集改成「猜测并成功」，而是增加了第二条**显式声明**的准入策略：
只省略已被声明、且不含正文文本的结构，逐项记账，并降低 `fidelity`。

<a id="借鉴来源"></a>

## 二、借鉴来源

| 来源 | 借用的思想 | 本项目落地方式 |
| --- | --- | --- |
| MiWork `miwork-types::artifacts::is_office_lock_sidecar()` | `~$`、`.~$`、`.~lock.`、`~wrl` 与 `.~中文.docx` 等 WPS/Word/LibreOffice owner 锁文件识别 | `file_filter.rs` 的 `LOCK_PREFIXES` / `LOCK_EXTENSIONS` |
| MiWork `miwork-kb-graph::ignore` | `.tmp/.crdownload/.part/.swp/.asd/.wbk/.xlk`、`Thumbs.db`、`.DS_Store` 等临时与系统元数据文件 | `file_filter.rs` 的 `TEMP_SUFFIXES` / `SYSTEM_NAMES` |
| MiWork / AnyDoc `anydoc::package::limits` | 有界包准入：单 entry、总解压、entry 数、XML 深度与节点预算分别设限 | `ooxml_compat.rs` 的 `MAX_COMPAT_INPUT_BYTES` / `MAX_COMPAT_PART_BYTES` / `MAX_COMPAT_DECODED_BYTES`；XML 深度与节点仍由 `xlsx::xml()` 控制 |
| MiWork `anydoc` 的 AlternateContent / 扩展处理、`ooxml_zip` 的包内重写 | 把扩展结构归一化为可解析形式，而不是逐个放宽 parser | `ooxml_compat.rs` 只在**内存中的 XML part** 上归一化；源 ZIP 与二进制 part 字节不变 |
| 上游审计中的 AnyDoc / office_oxide / officekit 分层 | 「包准入 → 必需部件校验 → 扩展处理」的层次 | 保持分层；不引入运行依赖，见 [上游审计](upstreams.md) |
| FileForge ADR-0001 | 不静默 fallback、所有损失进入报告 | `losses`、`warnings`、`fidelity` 三重声明；`strict` 仍为 library 默认 |

> 借鉴的是设计与边界，**没有**复制代码或引入新的运行依赖。`Cargo.toml` 未新增依赖。

<a id="策略对照"></a>

## 三、strict 与 lossy

| 项目 | `strict`（历史严格子集） | `lossy`（显式兼容策略） |
| --- | --- | --- |
| CLI | `--ooxml-compatibility strict` | **CLI 默认**；也可显式写 `lossy` |
| Library `Policy::new()` | **默认** | 需 `PolicyOptions { ooxml_compatibility: Lossy, .. }` |
| 源输入上限 | `min(--max-bytes, 4 MiB)` | `min(--max-bytes, 64 MiB)` |
| 单 XML part / 总解压 | 历史有界值 | 32 MiB / 128 MiB（仍有界） |
| 越出子集的非文本结构 | 整体失败 | 省略，并写入 `losses` |
| 含正文文本的未知结构 | 整体失败 | **仍然整体失败**（不丢正文） |
| 外部关系目标 | 拒绝 | 保留为惰性元数据，**从不 fetch** |
| 成功时 `fidelity` | 各提取器原有值 | `lossy_partial_content` |
| 成功时 `warnings` | 原有警告 | 额外 `ooxml_compatibility_policy` |
| 安全检查 | 完整 | **完整且不放宽** |

`--max-bytes` 在两种模式下都只降低、不提高上限；预算拒绝仍是 `security_rejected` / exit 4。

<a id="省略清单"></a>

## 四、什么可以省略，什么不能

lossy 模式下，`ooxml_compat.rs` 只对**内存中的 XML part** 做三类变换：

1. **已知非文本元数据剪枝**：`OMITTABLE_NAMES`（MCE 扩展、`extLst`、`custDataLst`、
   East-Asian 排版提示、`tblPrEx`、悬挂样式显示元数据、`a:hlinkClick` 惰性提示等）。
   只有当该子树不含任何 `t` / `v` / `f` / `instrText` / `delText` 文本时才剪掉。
   布局坐标（`wp:posOffset` 等）里的数字不算正文文本。
   DOCX 的 `w:sectPr/w:pgNumType` 仅在兼容模式省略，要求节点为空并且只含页码设置属性
   `w:start`、`w:fmt`、`w:chapStyle` 或 `w:chapSep`。省略时记录
   `ooxml_omitted_markup`，严格模式仍按历史子集拒绝该属性。此规则适用于节的页码设置，页码字段遵循原正文合同。
2. **整体形状省略**：图表 / SmartArt / OLE 的 `p:graphicFrame`，以及未被 `sldIdLst`
   引用的孤立 slide 部件（WPS「expanded」文件）。前提是形状内无正文文本。
3. **文本框线性化**：`w:pict` / `w:object` / `w:drawing` 中的 VML / DrawingML 文本框，
   把 `w:txbxContent` 内的段落文字按段落以 `\n` 连接为一个 `w:t`。文字**一个都不丢**，
   但文本框的位置、层级和阅读顺序不再保留，记为 `ooxml_textbox_linearized`。

**永不省略**：`PROTECTED_NAMES` 中所有被严格解析器 `only()` / `required()` 使用的结构名
（`t`、`r`、`p`、`body`、`spTree`、`nvSpPr`、`spPr`、`blipFill`、`graphicData`、
`sheetData`、`sldIdLst` 等）。这一层保护是必须的：把 `nvGrpSpPr` 之类的必需元素剪掉
会把准确的 `unsupported_pptx` 变成误导性的 `invalid_pptx`。

**不放松**：ZIP 元数据与本地头检查、CRC、宏 / VBA 拒绝、ZIP64、路径越界、
content types、XML 深度 / 节点 / attribute 预算、`--max-bytes`、外部目标 fetch。
归一化后的 XML 会重新过一次 `xlsx::xml()`；若重新解析失败，保留原始字节走正常诊断。

<a id="损失契约"></a>

## 五、报告契约

成功结果示例（字段省略）：

```json
{
  "status": "success",
  "fidelity": "lossy_partial_content",
  "warnings": [{ "code": "ooxml_compatibility_policy", "message": "..." }],
  "losses": [
    { "code": "ooxml_omitted_markup", "message": "..." },
    { "code": "ooxml_omitted_relationship", "message": "..." }
  ]
}
```

| `losses[].code` | 含义 |
| --- | --- |
| `ooxml_omitted_markup` | 剪掉的不含正文的扩展 / 元数据元素 |
| `ooxml_omitted_relationship` | 省略的非正文关系类型（图片、页眉页脚、批注、自定义 XML、notes 等） |
| `ooxml_external_target_inert` | 外部关系目标保留为惰性元数据，从不访问或下载 |
| `ooxml_omitted_shape` | 省略的图表 / SmartArt / OLE 图形框 |
| `ooxml_omitted_orphan_part` | 未被演示文稿引用的孤立 slide 部件 |
| `ooxml_textbox_linearized` | 文本框文字已线性化为正文，布局不再保留 |

`losses` 按类别聚合并限长（每类最多列出 12 个 key，其余以「另有 N 类未列出」表示），
因此 JSON 体积不随节点数增长。**失败路径同样会把已记录的省略写入 `losses`**，
便于定位；但失败时不会产生 `fidelity=lossy_partial_content`。

提取结果不是完整文档还原：版式、样式继承、母版文字、可见性、图表内容、
图片像素、页眉页脚故事、批注、文本框位置均不保留。消费方必须检查 `fidelity` 与 `losses`，
不能只看 `status=success`。

<a id="临时文件"></a>

## 六、临时 / 锁文件自动排除

基于**叶子文件名**判断，不读内容、不移动、不改名、不删除任何文件：

| reason | 匹配 |
| --- | --- |
| `office_lock_sidecar` | `~$`、`.~$`、`.~lock.`、`~wrl` 前缀；或 `.~` 前缀 + Office/ODF 扩展名 |
| `fileforge_atomic_staging` | `.fileforge-*.tmp` |
| `temporary_file` | `.tmp/.temp/.crdownload/.part/.partial/.download/.icloud/.swp/.swo/.swn/.asd/.wbk/.xlk/.bak~` |
| `system_metadata_file` | `Thumbs.db`、`.DS_Store`、`desktop.ini` 等 |

- **单文件显式输入**：返回 `transient_file_excluded`（exit 3），提示用 `--include-transient`。
- **`batch`**：在启动 worker 前跳过，写入 `BatchReport.skipped`，每项含原始 `index`、
  `path` 与 `reason`；`reports` 的顺序仍与未被跳过的输入一致。
- **`--include-transient`**：关闭排除，让文件走正常提取/探测路径（仍可能因为内容本身失败）。
- `capabilities.transient_file_exclusion` 声明上述规则。

<a id="诊断码"></a>

## 七、诊断码与可定位性

| 诊断码 | exit | 含义 |
| --- | --- | --- |
| `transient_file_excluded` | 3 | 临时 / owner 锁文件被默认排除 |
| `ooxml_container_mismatch` | 3 | 输入不以 ZIP 本地头开始；扩展名不决定容器类型 |
| `unsupported_docx/xlsx/pptx` | 3 | 仍越出子集（含正文文本的未知结构、宏等） |
| `invalid_docx/xlsx/pptx` | 2 | 结构歧义 / 非法 |
| `security_rejected` | 4 | 预算或安全策略拒绝（两种模式一致） |

失败消息会给出第一个越界元素、父元素、命名空间、`graphicData uri` 或关系类型；
`FILEFORGE_TRACE_INVALID=1` 可在 `invalid_*` 消息中显示调用点，便于语料归因。

<a id="验收"></a>

## 八、验收与复测

本地验证命令：

```sh
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all -- --check
cargo build --release --locked -p fileforge-cli
```

契约测试：`crates/fileforge-cli/tests/ooxml_compat.rs` 与
`crates/fileforge-core/src/ooxml_compat.rs` / `file_filter.rs` 的单元测试。
`crates/fileforge-cli/tests/docx.rs` 与 `pptx.rs` 的 `run()` 显式固定 `strict`，
保证历史 fail-closed 契约不被新默认值悄悄改变。

第一次发布验收中 16 份真实 Office 文件 0 份成功；本次重点复测（不重复 Markdown 语料）
30/30 通过，其中 12 份可读取的正式文件全部成功、1 份锁文件按设计排除、
3 份伪 `.xlsx` 精确分类为 `ooxml_container_mismatch`，3 条真实文件转换路线从失败转为成功。
复测数据在交付目录 `FileForge_Release_Test/retest/`，不在本仓库内。

<a id="未决边界"></a>

## 九、未决边界

常规范围说明已与警告区分，见[诊断分类与迁移](integration-contract.md#诊断分类与消费方迁移)。HTML/Markdown/表格表示不得覆盖提取阶段的 `lossy_partial_content`。图片导出复用同一策略，并完整保留供图片解析器校验的 DOCX drawing 子树，避免兼容预处理误删引用或几何结构；原始图片 payload 不做重编码。

- 不是通用 OOXML 解析 / 渲染 / 校验器；不解析 Strict 命名空间、加密包、legacy OLE2
  `.doc/.xls/.ppt`、图表数据、公式重算或 OCR。
- 文本框线性化只保证文字存在，不保证阅读顺序与视觉层级；如需要版式语义仍应走显式渲染路线。
- `OMITTABLE_NAMES` 与 `PROTECTED_NAMES` 是有意维护的白名单；新增真实语料结构时要同时补测试，
  不要直接放宽 `only()` / `required()`。
- 兼容策略只在 CLI 默认启用；嵌入 library 的调用方仍默认 strict，需显式选择 lossy。
