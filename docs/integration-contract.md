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
| PDF | 支持**文本层**提取（页级文本、页数、`pdf_type`、`needs_ocr`）；**没有渲染、OCR、版面重建** |
| 旧 `.doc` / `.xls` / `.ppt`（OLE2） | 支持存储文本/单元格/幻灯片文本；无版式、样式、宏、OLE 对象 |
| ODT / ODS / ODP | 支持 `content.xml` 正文；无版式、样式、公式求值、绘图 |
| RTF | 支持正文文本；无字体、表格结构、字段求值、嵌入对象 |
| EPUB | 支持按 spine 顺序读取正文；无样式、图片、渲染 |
| 加密 PDF / 加密 ODF / 受保护 OOXML / OOXML Strict | 拒绝，不尝试解密（`encrypted_document` / `encrypted_pdf` 等） |

扩展名不决定容器。伪装成 `.xlsx` 的非 ZIP 文件会得到 `ooxml_container_mismatch`（exit 3），
而不是被当成表格读取。伪装成 `.docx` 的 OLE2 文件会走旧版 Office 读取路径，而不是被拒绝。
详见[格式能力矩阵](format-matrix.md)与[存储文本读取契约](stored-text-extraction.md)。
上表之外的已知缺口（XLS 日期显示为序列号、公式字符串丢失、PDF 单页失败导致整篇失败等）
集中记在[未完成事项与已知限制](known-gaps.md)，接入前建议先读一遍。

### 用 `document` 一次读完，而不是自己拼格式判断

`document <input> [--to text]` 是面向「我只要文本」的调用方的入口：它先探测容器，再路由到
拥有该格式的读取器，并以统一信封返回。字段名对齐下游 `ExtractResult` 习惯：

```json
{
  "status": "success",
  "format": "odt",
  "source": "stored_odf_text",
  "text": "…",
  "text_chars": 512,
  "sections": [{"name": "Body", "text": "…"}],
  "pages": null,
  "needs_ocr": false,
  "pdf_type": null,
  "pages_needing_ocr": [],
  "engine": "fileforge-odf",
  "fidelity": "stored_text_only_no_layout",
  "input": {"detected_format": "odf", "...": "..."},
  "diagnostics": [],
  "warnings": [],
  "exit_code": 0
}
```

- `format` 是**读取到的具体家族**（`odt`/`ods`/`odp`/`doc`/`xls`/`ppt`/…），
  `input.detected_format` 是**探测能证明的容器**（`odf`/`ole2`/`ooxml_word`/…）。两者不同是正常的：
  容器层无法区分 ODF 三兄弟，只有读出 `content.xml` 才知道是哪一个。
- `pages`/`needs_ocr`/`pdf_type`/`pages_needing_ocr` **只有 PDF 有值**，其余全部为 `null`/`false`/`[]`，
  不会用「页数未知但看起来像 1」这类猜测填充。
- `source` 说明文本从哪条路径来（`pdf_text_layer`、`stored_legacy_text`、`stored_odf_text`、
  `stored_rtf_text`、`stored_epub_text`、`stored_body_text`、`stored_cell_values`、
  `stored_slide_text`、`decoded_utf8_text`）。**没有 `ocr`、没有 `cloud` 取值**。
- `--to text` 输出原始 UTF-8 文本；其余情况输出报告。Markdown 不是读取目标（`--to md` → exit 2），
  需要 Markdown 请走 `convert`。

`document` 覆盖全部可读格式，但**不改变**任何单格式的预算、校验与拒绝规则；它只是把选择权从
调用方移到探测结果。批量场景仍应使用 `batch`，并检查 `skipped`。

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
