# 消费方集成契约

本文是**把 FileForge 作为库或 CLI 接入其它系统时**必须遵守的最小契约集合，面向调用方而不是格式实现者。
各格式的细节见对应提取/转换文档；本文只列「不看就会出错」的部分。

## 一、先做能力发现，不要硬编码

接入时应读取 `capabilities` 与 `formats` 的 JSON 输出，而不是根据版本号或文件名猜测能力：

- `formats.conversion_output` 是**封闭枚举**：`["csv","tsv","html","md","xlsx"]`。
- `capabilities.conversion_targets` 给出同一枚举、`unsupported_examples`，以及两类拒绝行为：
  - `plan --to <未支持目标>` → `no_conversion_engine`，exit 3，不产出任何文件；
  - `convert --to <未支持目标>` → `invalid_arguments`，exit 2，参数解析阶段即拒绝。
- `capabilities.rendering` 是渲染能力的机器可读声明，当前**所有字段均为 `false`**。

目标名称本身不构成能力声明。传入 `png`、`pdf`、`jpeg`、`webp` 不会得到图片，只会得到明确的拒绝。

## 二、渲染能力不存在（重要）

| 需求 | FileForge |
| --- | --- |
| PPT/PPTX/DOC/DOCX → 图片（PNG/JPEG/WebP） | 不支持 |
| 任意文档 → PDF | 不支持 |
| PDF → 页面图片 | 不支持 |
| 保留版式、字体、母版、分页的「高保真转换」 | 不支持 |

`convert --format docx|pptx --to html` 是把**已提取的存储文本**套进静态 HTML 模板，报告
`rendering_performed:false`、`fidelity=..._not_visual_fidelity`，没有样式、分页、位置或图片重建。
PPTX→HTML 中的 `[Picture N: image content not extracted]` 是固定缺失标记，不是图片。

`extract-image` 容易误读：它把 PPTX/DOCX 包内**已嵌入**的图片原始字节导出为文件，报告
`fidelity=original_embedded_bytes_structure_only`、`image_decoded=false`、`ocr_performed=false`，
且受导出预算约束（数 MB 的内嵌图会被 `security_rejected` 拒绝）。它是**字节透传，不是页面渲染**。

`image` 子命令（需 `image-processing` feature）只处理**已经存在的位图文件**的
info/transcode/resize/crop/rotate/reencode/optimize，不接受文档作为输入。

依据见 [ADR-0001](decisions/ADR-0001-dependency-selection.md)、[ADR-0003](decisions/ADR-0003-pptx-rendering.md)、
[上游选型审计](upstreams.md) 与[路线图](roadmap.md)。内容提取、结构化编辑、视觉渲染被刻意视为独立能力；
**不能用「文本提取成功」冒充「视觉转换成功」**。

## 三、每次调用都必须检查报告字段

CLI 默认 `--ooxml-compatibility lossy`，成功响应**可能是显式声明的部分内容**：

| 字段 | 消费方义务 |
| --- | --- |
| `status` | 只把 `success` 当作成功；`unsupported` / `failed` 不得当作空结果 |
| `exit_code` | 以退出码为准，不要只看 stdout 是否有 JSON |
| `fidelity` | `lossy_partial_content` 表示**部分内容**，不是完整文档还原 |
| `losses` | 逐条记录被省略的结构；消费方必须检查，必要时改用 `strict` 或换用其它工具 |
| `warnings` | `ooxml_compatibility_policy` 出现时说明结果经过兼容策略处理 |
| `output_sha256` | 精确产物 UTF-8 字节的 SHA-256，不是 JSON 框架、不是源文件真实性证明 |

若业务要求「任何越界结构都整体失败」，显式传 `--ooxml-compatibility strict`；库侧 `Policy::new()` 默认就是 `strict`。
详见 [OOXML 兼容策略、损失契约与临时文件排除](ooxml-compatibility.md)。

## 四、输入格式覆盖是窄的

| 输入 | 状态 |
| --- | --- |
| DOCX / XLSX / PPTX | 仅 Transitional OOXML 的**已声明子集**，且为存储内容而非可见内容 |
| CSV / TSV / 纯 UTF-8 文本 | 支持，需显式指定格式 |
| Markdown | 只按 UTF-8 纯文本读取，不解析 Markdown 语义 |
| PNG / JPEG / WebP | 仅 `image` 子命令处理已有位图（需 feature） |
| PDF | 只有 `%PDF-` 头部证据；`text_extraction:false`、`rendering:false` |
| 旧 `.doc` / `.xls` / `.ppt`（OLE2） | 不支持读取或转换 |
| ODF / RTF / EPUB / 加密包 / OOXML Strict | 不支持 |

扩展名不决定容器。伪装成 `.xlsx` 的非 ZIP 文件会得到 `ooxml_container_mismatch`（exit 3），
而不是被当成表格读取。详见[格式能力矩阵](format-matrix.md)。

## 五、文件发布与 Windows 行为

`--output-root` 与 `--output` 必须成对给出，且 `--output-root` 建议使用**绝对路径**、指向已存在的可信目录。
产物采用原子 no-replace 写入，**绝不覆盖**已有文件（重复同名返回 `output_exists`）。

Windows/macOS 上成功发布返回 `output_published_not_durable`（exit 1）：
文件已写出并完成 sync，但**目录持久性未确认**。消费方不能只看退出码判断失败，
应检查 `publication.sha256`、产物是否存在与内容，并自行决定 fsync/校验/对账。
未知结果需要对账，不要盲目重试或删除目标。见[原子输出](atomic-output.md)。

`--output-root` 使用相对路径会返回 `output_io_error`；这是路径解析限制，不是产物生成失败。

## 六、预算与不可变性

- 提取源上限：`strict` 为 `min(--max-bytes, 4 MiB)`，`lossy` 为 `min(--max-bytes, 64 MiB)`。
- 安全检查（容器元数据、CRC、宏/VBA、路径越界、XML 结构、源预算）在 `lossy` 下**不放宽**。
- 源文件只读；兼容策略只归一化内存中的 XML part，不修改源 ZIP 与二进制 part。
- 外部关系目标保留为惰性元数据，**从不 fetch**。
- `verify` 核对的是当前版本重新生成的精确字节，不是语义/视觉等价，也不是稳定快照。

## 七、退出码

| exit | 含义 |
| --- | --- |
| 0 | 成功 |
| 1 | I/O 或发布持久性未确认（包括 `output_published_not_durable`） |
| 2 | 参数/输入无效（包括 `invalid_arguments`、`invalid_delimited_text`、`invalid_docx` 等） |
| 3 | 无支持的转换路线、不支持的结构、临时文件被排除、容器错配 |
| 4 | 安全策略拒绝（预算超限、容器元数据异常） |
| 6 | `verify` 字节不一致 |

## 八、反模式

- ❌ 把 `convert --to html` 的结果当作「文档转网页/转图片」交付给终端用户看。
- ❌ 看到 `status:success` 就认为拿到了完整文档，忽略 `fidelity` 与 `losses`。
- ❌ 用 `extract-image` 或 `image transcode` 实现「幻灯片转图片」。
- ❌ 忽略 `output_published_not_durable` 直接按 exit 1 回滚或重复发布同名文件。
- ❌ 依赖文件名推断格式；所有提取/转换都必须显式给 `--format`。
- ❌ 在批量任务里假设会自动递归扫描目录；`batch` 只处理显式输入列表，并会把临时/锁文件写入 `skipped`。
