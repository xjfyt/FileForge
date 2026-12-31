# 消费方集成契约

本文是**把 FileForge 作为库或 CLI 接入其它系统时**必须遵守的最小契约集合，面向调用方而不是格式实现者。
各格式的细节见对应提取/转换文档；本文只列「不看就会出错」的部分。

任务入口、完整路线及构建依赖统一见[能力总览](capabilities.md)。`convert` 的目标枚举只约束该命令；PPTX/PPT → PNG/JPG、Office → PDF 走 `render`，可编辑格式转换走 `reformat`，已有位图处理走可选 `image`。

## 一、先做能力发现，不要硬编码

接入时应读取 `capabilities` 与 `formats` 的 JSON 输出，而不是根据版本号或文件名猜测能力：

- `formats.conversion_output` 是**封闭枚举**：`["csv","tsv","html","md","xlsx"]`。
- `capabilities.conversion_targets` 给出同一枚举、`unsupported_examples`，以及两类拒绝行为：
  - `plan --to <未支持目标>` → `no_conversion_engine`，exit 3，不产出任何文件；
  - `convert --to <未支持目标>` → `invalid_arguments`，exit 2，参数解析阶段即拒绝。
- `capabilities.rendering` 单独报告 `render` 路线。读取 `available`、`backends` 和 `required_flag` 确认可用的接口，再配置对应的本地可执行文件和受信输入目录。
- `capabilities.rendering.native_pdf.available` 单独报告进程内 Hayro PDF 页图路线。启用时可按 `native_pdf.required_flags` 调用。其 `office_exports.available` 报告 LibreOffice 导出页图是否可显式选用同一栅格器。

目标名称取决于命令。页图和 PDF 导出走 `render`，已有位图的 JPEG 或 WebP 转码走 `image`。

### 共享消费方验收

[CLI v1 离线向量](../contracts/cli-consumer-v1/README.md) 提供按固定摘要识别的合成源文件和机器断言。MiWork 等消费者可对同一份夹具验证探测、PDF 页树、抽样、选页正文、文本字节窗口、源变更和发布状态。调用方需分别处理进程退出码、回执 `status` 与子命令的业务字段。已知 schema 允许附加字段。缺少原合同所需的字段、报告版本未知、报告不是一份完整 JSON 或进程退出与报告退出码冲突时，应拒绝该回执。

| 路线 | 必须验证的边界 |
| --- | --- |
| `inspect` | 可识别前缀和哈希与文档结构验证是独立事实。`prefix_only` 不提供页数或正文。 |
| `document-info` | 页树验证后的 `pagination.count` 用于查页数。`metadata_only` 未查任何页正文，`sample_only` 只返回所选页的状态。抽样页局部失败可返回 `partial` / 5，仍有可信页数，按每页状态区分文字、待 OCR 和解码失败。 |
| `document --sections-only` | `pages_selected` 是升序的一基原页号。`sections` 只包含成功检查的选中页，空页也有对应节。以 `pages_needing_ocr` 标记已检查但无可读文字的页，以 `pages_undecodable` 标记失败页。`partial` / 5 仅在显式允许部分正文时接受。选页范围外页面未知，聚合 `text` 为空符合该表示。 |
| `document --docx-body` | 成功时源 SHA-256 及计数均对应已解析的字节。核对 `source`、`engine` 和 `fidelity` 后使用 `text`、`Body` 节和 `losses`。若传入 `--revision-view`，成功回执的 `revision_view` 必须与请求一致。源摘要失配时返回 `document_source_changed` 及退出码 2。 [DOCX 正文契约](docx-extraction.md#校验来源后读取正文) |
| `pptx-notes` | `presentation_notes.slides` 按原始一基页号，匹配当前源演示。无备注的 `notes_part:null` 与已绑定部件的空正文有独立含义。兼容模式省略现存的未引用备注并记录损失，严格模式拒绝。参见 [PPTX 备注范围](pptx-extraction.md#演讲者备注)。 |
| `read-text` | `start_byte`、`end_byte` 和 `next_offset` 是物理字节位置，可跨行或拆 CRLF。`entire_source_validated:false` 明确限制检查范围；续读不承诺跨调用源快照一致。 |
| 原子发布 | 以 `publication.state`、产物路径、字节数及哈希对账。`published_not_durable` / 1 可伴随完整已发布产物；`publication_unknown` / 1 先核验再决定下一步。`not_published` 的碰撞保留现存文件。 |

## 二、页图与 PDF 渲染

| `--backend` | 输入 | 输出 |
| --- | --- | --- |
| `wordcraft` | DOC / DOCX | PDF / PNG / JPG |
| `deckcraft` | PPTX | PDF / PNG / JPG |
| `libreoffice` | DOC / DOCX / PPT / PPTX / XLS / XLSX / ODT / ODS / ODP / RTF | PDF / PNG / JPG |
| `poppler` | PDF | PNG / JPG |
| `hayro`（构建 feature `pdf-render-native`） | PDF | PNG / JPG |
| `wordcraft-native`（构建 feature `word-render-native`） | DOC / DOCX | PDF / PNG / JPG |
| `deckcraft-native`（构建 feature `pptx-render-native`） | PPTX | PDF / PNG / JPG |

原生 Office 的 `--trusted-input` 也须取得调用方授权。选择 `wordcraft-native` 前检查 `capabilities.rendering.native_office` 中该项可用、支持请求格式且 `external_processes=false`。不传外部 Office 或 Poppler 路径。整篇 PDF 输出一个 `document.pdf`，可用 `--expect-sha256` 绑定原件。

`deckcraft-native` 成功回执与 `manifest.json` 顶层均含 `font_check`。`missing_families` 按导出页扫描顺序列出最多 16 个缺失字体族名，每个最多 100 个字符。非空时 `warnings` 含 `deckcraft_missing_font_family`。超出检查预算、无法解析幻灯片上下文或略过超长及含控制符的名称时 `truncated=true`。其他后端或旧版可省略该字段或返回 null。空列表仅表示在检查范围内未发现缺失字体族，不验证字形覆盖、实际替代字体或视觉保真。详见[检查范围](desktop-office-runtime.md)。

```sh
fileforge --root /trusted/in --json render deck.pptx --backend deckcraft \
  --office-exe /tools/deckcraft-cli --poppler-bin /tools/poppler/bin \
  --output-dir /trusted/out --trusted-input --to png --pages 1,3-5 \
  --max-side 1600 --timeout-secs 120
```

- 使用绝对路径配置 `--office-exe` 和 `--poppler-bin`。`poppler` 后端直接读取 PDF，不传 `--office-exe`。
- OOXML 输入按容器和主内容类型识别。带宏的 OOXML 包和模板类型不在 DOCX/PPTX 渲染路线内。
- PDF 导出包含整篇。PNG 和 JPG 默认一次导出全部页面；省略 `--pages` 或传 `--pages all` 均可。指定 `--pages 1,3-5` 时只导出所选页。使用导出后 PDF 的 1 基页码，PDF 输入则使用原文件的页码。`--max-side` 控制最长边的像素数。
- Calc 按工作簿的打印设置分页。对 XLSX 可用 `--sheet "精确表名"` 只打印该可见工作表，再加 `--range B2:D8` 覆盖原打印区并移除重复打印标题。省略区域会保留该表的原打印设置。回执的 `xlsx_print_selection` 记录选择。该路线支持由普通工作表组成的未签名 XLSX，处理私有副本，保留其他表供公式引用。页眉、页脚及跨越区域边界的对象仍受 Calc 排版规则控制。
- `--whole-sheet` 适用于 LibreOffice 的 XLS、XLSX、ODS，启用 Calc 的 `SinglePageSheets`。每张表完整排成一页，包括隐藏表，并忽略纸张和打印区域。回执警告为 `whole_sheet_includes_hidden_sheets`。该参数与 `--sheet` 和 `--range` 互斥。输出仍使用排版后的 PDF 页码和既有像素、字节预算。 [LibreOffice PDF 参数](https://help.libreoffice.org/latest/en-US/text/shared/guide/pdf_params.html)
- `--output-dir` 指向已存在的目录。每次成功渲染生成唯一任务目录，包含产物和最后发布的 `manifest.json`。JSON 的 `page_count` 是整份布局 PDF 的页数，`pages_selected` 列出本次页码，`outputs` 只列本次产物（PDF 目标只生成一个整篇文件）。使用 `output_dir` 和 `outputs[].path` 定位产物。页图条目还提供 `source_page`、`width`、`height`、`sha256` 和 `size_bytes`。调用方以成功回执或完整清单为准，进程异常中止时可能留下未完成目录。
- `--trusted-input` 声明输入可信并启用外部引擎。调用方应只把经过信任判断的文件交给该入口，并使用可信的引擎路径和输出目录。执行不具备 OS 沙箱或断网保证，也不自动切换后端。

### 原生 PDF 页图

```sh
fileforge --root /input --json render original.pdf --backend hayro \
  --output-dir /output --to png --pages 1,3-5 --expect-sha256 <source-sha256>
```

`--backend hayro` 需要 `pdf-render-native` 构建 feature，使用 Hayro 0.8.0 进程内解析与光栅化。依赖路径参数 `--poppler-bin` 和 `--office-exe` 在该路线返回参数错误。无须 `--trusted-input`。输入仍受文件准入、源字节和页数预算限制。给定 `--expect-sha256` 时，在识别 PDF 前核对同一份待解析字节。

回执的 `engine` 和 `rasterizer` 均为 `hayro`。`input` 含源 SHA-256、格式、长度和输入参数路径。`page_count` 为原 PDF 页数，`pages_selected` 与 `outputs[].source_page` 使用升序的一基原页号。每页输出沿用 `page-0001.png` / `page-0001.jpg` 命名和尺寸、长度、摘要回执。最终 `manifest.json` 与成功 JSON 一致。预算或其他渲染错误清理本次临时目录。

单份 PDF 的 `render --backend hayro` 还接受两个独立可选参数。宿主先核对 `capabilities.rendering.native_pdf.available` 和同对象下的参数名。其他后端、Office 中间 PDF 和批量渲染均不接受这两个参数。

| 能力字段 | 参数 | 行为及成功回执根字段 |
| --- | --- | --- |
| `pdf_box_units_flag` | `--pdf-box-units` | 按旋转后的页框宽高计算缩放，忽略 `UserUnit`。以单精度计算 `min(max_side / max(width, height), 2)`，适合使用原始页框坐标的 OCR。返回 `pdf_box_units=true` |
| `max_source_pages_flag` | `--max-source-pages N` | 允许 1 到 5000 页，解析页树后、选页和渲染前检查整份文档。超限返回 `security_rejected`，退出码 4。成功返回 `max_source_pages=N` |

省略参数时省略对应回执字段。以下调用要求完整输出所有页面，源文件与累计 PNG 各限 20 MiB，最多 16 页，总预算 4000 万像素。预算按每页缩放后宽高分别向上取整的乘积累计，实际 PNG 尺寸由 Hayro 截断到整数。任一页失败时不发布部分结果。

```sh
fileforge --root /input --json --max-bytes 20971520 render original.pdf --backend hayro \
  --pdf-box-units --max-source-pages 16 --max-side 1600 --max-total-pixels 40000000 \
  --max-output-bytes 20971520 --to png --output-dir /output
```

默认白底、最长边 1600 像素、相对 PDF 物理尺寸放大最多 2 倍、JPEG 质量 90。Hayro 以页面的正 `UserUnit` 把裁切框坐标换算为物理点，再限制最长边和像素预算。JPEG 从光栅像素直接编码。每份源最多 64 MiB、5000 页、选中 256 页。默认总预算为 256M 像素和 128 MiB 产物。产物像素预算按配置缩放后向上取整计量。渲染缓存按文档隔离，每八个选中页重建，能力字段为 `rendering.native_pdf.max_pages_per_render_cache`。默认 90 秒，读取、解析及各页光栅化前后检查期限。单次同步调用结束前无法从 CLI 内中断，需要严格总期限的宿主应控制整个 worker 进程。
- 字体和版式取决于实际引擎、安装版本和本地字库。macOS 上的 LibreOffice 渲染和重排在未指定 `FONTCONFIG_FILE` 时，使用系统、用户及系统字体资产目录。每次任务生成独立配置，Fontconfig 索引可跨任务复用，位于 Darwin 用户缓存目录的 `com.fileforge.fontconfig` 子目录。缓存目录必须由当前用户所有、权限为 0700 且为实际目录。无法使用时回退到任务内缓存。调用方已有的 `FONTCONFIG_FILE` 会保留。部署仍应固定字体并对照实际页图。DeckCraft 0.17.0 的 PDF 会跳过隐藏幻灯片，LibreOffice Impress 则显式请求导出隐藏页。DeckCraft 的 PDF 以栅格画面为主，提高输出像素数不会恢复矢量细节。报告中的哈希用于核对产物字节。
- macOS 上的 LibreOffice 演示渲染默认按原字体、Hiragino Sans GB、PingFang SC 的顺序匹配 `Microsoft YaHei` 或 `微软雅黑`。适用的输入格式与候选列表由 `rendering.libreoffice_macos_yahei_fallbacks` 报告。
- 多核 macOS 可将至少四页的连续 Poppler PNG 批次拆成两个进程。两段共享原暂存像素预算、任务期限和产物上限，并按源页序验证和交付。每份文档的潜在并发上限由 `rendering.poppler_max_png_workers_per_document` 报告。批量任务的并行文档数另由 `--jobs` 控制。
- WordCraft 0.17.0 可能在跳过不可解码的嵌图后仍成功导出。若配置的 WordCraft 构建支持 `convert --strict`，可传 `--wordcraft-strict`，让引擎在缺字或图片无法解码时拒绝导出。0.17.0 发布版不识别该参数。PNG 验证能确认产物可解码及尺寸合规，源稿内容仍需独立对照。 [WordCraft 验证记录](upstreams.md)
- 输入上限 64 MiB（可用 `--max-bytes` 降低），布局 PDF 128 MiB，最多检查 5000 个源页，选中页图与整篇导出最多 256 页。XLSX 打印区域最多 100 万格。子进程共享从任务开始计时的 `--timeout-secs`，PDF 输入默认 90 秒，Office 默认 120 秒，可设 1 至 600 秒。成功清单记录实际时限。
- `--max-side` 为最长边像素数，默认 1600，可设 64 至 4096。JPEG 的 `--jpeg-quality` 默认 90，可设 1 至 100。页图的 `--max-total-pixels` 默认 256000000，可设 1 至 1000000000，按实测宽高逐页累加。所有产物的 `--max-output-bytes` 默认 134217728，可设 1 至 268435456，PDF 仍受布局 PDF 的 128 MiB 上限。任一产物预算超限返回 `security_rejected` 和退出码 4，任务不发布成功清单。预算约束接收的产物，外部引擎自身的内存和临时磁盘占用取决于宿主。
- 成功清单的 `output_controls` 记录生效值、合计像素 `total_pixels` 和仅计算产物的字节数 `total_output_bytes`；不适用的图像字段为 `null`。能力报告 `rendering.output_controls` 给出默认值和参数范围；`batch_render.output_controls_per_input` 的预算分别应用至每份输入。
- `rendering.process_lifetime` 和 `reformat.process_lifetime` 报告清理策略。Windows 把引擎挂起加入私有 Job 后再运行，超时、成功和引擎非零退出均确认 Job 已清空。无法加入 Job 时拒绝启动。无法确认清理时返回 `render_process_cleanup_failed`，不发布成功回执。Unix 在成功、非零退出、超时和监控失败后均终止引擎所在进程组，报告 `unix_process_group_on_exit`。主动脱离进程组的后代及 FileForge 被强制结束的场景仍由宿主监督。 [本地跨平台验收](platform-local-validation.md) · [Windows Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects)

```sh
fileforge --root /trusted/in --json render costs.xlsx --backend libreoffice \
  --office-exe /tools/soffice --output-dir /trusted/out --trusted-input \
  --sheet '费用 甲' --range B2:D8 --to pdf
```

### LibreOffice 排版与 Hayro 出图

```sh
fileforge --root /trusted/in --json render deck.pptx --backend libreoffice \
  --office-exe /tools/soffice --trusted-input --rasterizer hayro \
  --output-dir /trusted/out --to png --pages 1,3-5
```

`--rasterizer hayro` 需要 `pdf-render-native`，适用于 `--backend libreoffice` 的 PNG/JPG 目标。该模式仍启动配置的 LibreOffice，需要 `--trusted-input`。它以 Hayro 读取临时排版 PDF，无需 Poppler，显式传 `--poppler-bin` 会返回参数错误。引擎预检仍报告该后端默认路线的依赖。清单 `engine=libreoffice`、`rasterizer=hayro`，`input.sha256` 来自原稿，页码来自排版 PDF。出图采用上述原生栅格器的缩放和逐页预算。

整表出图可以组合两个选项。大工作表等比缩放到像素预算时，文字和图形也会随之缩小。

```sh
fileforge --root /trusted/in --json render workbook.xls --backend libreoffice \
  --office-exe /tools/soffice --trusted-input --whole-sheet --rasterizer hayro \
  --output-dir /trusted/out --to png
```

### MiWork 和其他智能体接入

调用方从显式配置选择后端，用参数数组启动 FileForge，检查进程退出码及 JSON 状态，再验证和登记本次产物。
MiWork 应在宿主保留工作区读写检查、进程权限和取消控制、云服务路由以及产物登记。
PNG 的 `outputs[].source_page` 可映射到 MiWork 的 `renderedPageMap[].sourcePage`，`path` 映射到该条目的 `path`。
对于 Office 输入，映射的基准是引擎导出的 PDF，应先确认隐藏页等行为满足宿主的页码约定。
当前只读 MCP 工具集不提供 `render`。 [MCP 合同](mcp-stdio.md)

### Office 格式转换

`reformat` 要求指定 `--from`、`--to` 和已有的 `--output-dir`，默认使用 FileForge 内置的文档转换。可用 `--backend` 选择其他转换器。外部后端另需 `--trusted-input` 和绝对路径 `--engine-exe`。Rust Word、静态 HTML 后端也要求 `--trusted-input`。可传 `--expect-sha256` 在解析和转换之前核验实际输入字节。 [桌面 Office 转换组件](desktop-office-runtime.md)
LibreOffice 执行 DOC/RTF → DOCX、XLS → XLSX 和 PPT → PPTX。
Pandoc 执行 Markdown/HTML/TXT → DOCX、DOCX → Markdown/HTML/TXT、Markdown ↔ HTML、HTML → TXT、TXT → HTML，以及文本型 PDF → DOCX。
后者把可完整解码的已存储文本作为惰性文本写入新文档，报告 `fidelity=stored_pdf_text_only_no_layout`。
遇到扫描页或无法解码的字形会整体拒绝，表格、图片和原版式需使用其他服务。
Markdown/HTML/TXT 可先转 DOCX，再交给 `render` 出 PDF 或页图。这条路线采用文档布局，浏览器 CSS 和外部资源另由宿主处理。TXT 和 PDF 的文字桥接上限为 4 MiB。

```sh
fileforge --root /trusted/in --json reformat old.ppt --backend libreoffice \
  --engine-exe /tools/soffice --from ppt --to pptx --output-dir /trusted/out --trusted-input
```

### 原生文档转换

```sh
fileforge --root /input --json reformat report.markdown \
  --from md --to json --profile miwork-pandoc --output-dir /output
```

默认内置转换在 `capabilities.reformat.default_backend` 登记为 `native`，属性见 `native_document`，格式路线见 `capabilities.reformat.optional_routes` 中的 `backend: native`。FileForge 用显式 `--from` 解析已准入的字节，因此同类扩展名可直接使用。`fileforge` profile 把 TXT 输入视为字面文本、输出 TXT 为纯文字、输出 HTML 为独立文档。`miwork-pandoc` profile 将 TXT 输入按 Markdown、TXT 输出按旧 Markdown 表示处理，输出 HTML 片段。MD → JSON 的 `document.json` 采用 `[1,23,1,2]` API 版本，含 `meta` 和 `blocks`，用于消费方保留自己的 Word 样式。PDF → DOCX 延续完整存储文字层桥接约定。

旧 RTF 使用转换器无法处理的已知代码页时，FileForge 可按原始字节解码正文，例如 CP936、CP950、CP932、CP949。若正文实际使用该代码页的非 ASCII 字节，输出只携带文字，回执标记 `stored_rtf_text_only_no_layout` 及 `reformat_native_rtf_stored_text_only`，格式及辅助故事没有重建。仅声明代码页而使用 Unicode 转义的正文继续走常规转换。遇未知代码页或不能完整解码的正文会拒绝发布。

`missing_resources` 也使用主文档目录下归一化的相对路径，只记录受约束的文件打开返回不存在的资源。读取错误、权限拒绝及未能嵌入的其他资源不进入该列表。消费方可以用此字段从自己的授权文件系统暂存缺失资源并重新运行。

`miwork-pandoc` 的 HTML 公式使用受管 Pandoc 3.10 默认的普通 HTML 表示，`fileforge` 独立文档使用 MathML。

独立 HTML 指输出包含完整的 HTML 文档结构。DOCX → MD/HTML 可能保留 `media/…` 引用，本转换只交付一个文档产物。需要单独导出内嵌图片时可使用 [图片提取](#已存储内容和嵌入图像)。

DOCX 读入时，普通正文前存在旧 VML 文本框的段落会报告 `reformat_native_vml_textbox_reading_order`。这类段落的文字可保留，原生阅读顺序可能与 Pandoc 3.10 不同。读取检查使用有界的主 XML 和命名空间校验。

回执 `engine=native`，包含 `profile`、`input.sha256`、`output_format`、`outputs` 与作业目录的 `manifest.json`。主文档上限 64 MiB，输出上限 128 MiB。文本换行在解析前归一，摘要始终绑定输入原字节。资源读取使用与主文档同一受约束文件策略，基于主文档目录，最多 128 路径、路径名最多 4096 字节、每个资源 16 MiB、合计 64 MiB。`resource_reads` 列出成功读取的相对资源路径，使用 `/` 分隔，消费方可以根据宿主权限复核。资源超限、越权路径和写入过程中的网络获取请求在输出发布前失败。资源不存在或无法嵌入时可带 `reformat_native_resource_unavailable` 完成，由调用者查看 `warnings` 和 `losses`。HTML 可能包括源文档链接和标记，显示方式由宿主决定。可检查 `diagnostics` 了解转换器发出的其他结构化信息。原生转换检查阶段截止时间，宿主仍可结束整个 worker 进程以执行硬超时或取消。

### 可编辑 PPTX 选页

```sh
fileforge --root /input --json pptx-slice deck.pptx --slides 1,3-5 \
  --output-dir /output --expect-sha256 <source-sha256>
```

`capabilities.pptx_slice` 报告入口与预算。支持未加密的 Transitional PPTX，无需外部进程。选页以一基原幻灯片为准，保留输入的原始顺序，重复、重叠和越界会被拒绝。输出父目录须已存在。源文件最多 64 MiB、256 张幻灯片。每次成功发布 `selected.pptx` 与 `manifest.json`，`slide_map` 给出一基 `source_slide` 与 `output_slide`，`outputs` 附带产物摘要。

选中全部时保留源字节。部分选页复制所选页与可达部件，保留重写 XML 中原有的 UTF-8 BOM，删除文档整体属性、设置与指向落选页的关系时在 `losses` 中报告。所选页可能继续携带共享媒体、备注、外部引用或嵌入对象，分享前应按宿主流程检查。演示应用可能按新页位置重算动态页码。结构检查、产物相等和实际渲染效果分别验收。

### 模型与线上服务边界

PDF 优先用 `document-info` 取得页树计数，再按 1 基源页读取 `document --json --pages`。未检查的页保持未知。分别消费 `pages_needing_ocr` 与 `pages_undecodable`，选页报告中的全局 `needs_ocr` 只表示文档级事实。框线表工作簿通过 `pdf-tables-xlsx` 单独发布，回执 `conversion.sheets[].source_page` 映射源页，工作表按产物顺序编号。

跨调用引用同一版 PDF 时，用 `document-info --sha256` 获取 `input.sha256`，后续将它传给 `document --json --sections-only`、`render` 或 `pdf-slice` 的 `--expect-sha256`。校验针对本次解码的内存字节或交给引擎的暂存源字节。摘要不匹配返回 `document_source_changed`（退出 2），不读取页正文或启动外部引擎。MiWork `pdf_read(mode=info)` 返回 `sourceSha256`，选页正文与 `file_convert(engine=local)` 的显式 PDF 选页出图均可传 `expectedSha256`。

用 `pdf-slice` 交付选页 PDF。必须传入显式 `--pages`、`--qpdf-exe`、`--poppler-bin`、`--trusted-input` 和 `--output-dir`。输入和产物由 `pdfinfo` 检查页数，输出 `selected.pdf` 与 `manifest.json`。`page_map` 将 1 基的 `source_page` 映射到 `output_page`。裁页会丢失部分文档级结构，选页仍可能带入共享资源或注释信息。跨权限传递前需要独立审查。

### 批量正文和页图

`batch-document INPUT... --jobs 4` 接收最多 32 个显式输入。默认省略重复的分节文字，每项 JSON 上限 128 KiB，可用 `--max-report-bytes` 设为 4 KiB 至 1 MiB。超过单项预算时返回 `batch_document_report_limit`，其他项继续。

`batch-render` 接收最多 8 份 PDF，默认串行，可用 `--jobs 2` 并行。必须显式指定每份文档适用的 `--pages`。默认 Poppler 路线须传 `--poppler-bin` 和 `--trusted-input`。`pdf-render-native` 构建可显式选择 `--backend hayro`。该路线无需外部可执行文件和 `--trusted-input`。能力字段为 `batch_render.native_pdf`。两条路线的时限和像素、字节预算均逐份生效。参数无效时整批在执行前失败，某份 PDF 页码越界只影响该项。成功项各自保留目录和清单。

```sh
fileforge --root /input --json batch-render first.pdf second.pdf \
  --backend hayro --pages 1,3 --to jpg --jobs 2 --output-dir /output
```

单个 PPTX 合读正文和备注使用 `--json document --include-speaker-notes`。调用方可添加 `--slides 1,3-5`，以 `source_slide_count` 核对全篇页数，以 `speaker_notes[].slide_index` 核对返回页序。整包入场校验和源 SHA-256 均覆盖全篇，可用 `--expect-sha256` 在解包正文和备注前拒绝版本变化。 [PPTX 备注合同](pptx-extraction.md#演讲者备注)

两个批量入口按提交顺序返回 `reports[].index`（从 0 开始）和 `reports[].report`。全部成功退出 0，部分成功退出 5，全部资源拒绝退出 4，其余全部失败退出 1。以单项回执确定结果和产物。

### Office 目录与正文定位

`office-inventory --format xlsx` 从工作簿声明列出工作表名、顺序和可见性，不解码工作表内容。`--include-defined-names` 显式返回定义名称及惰性表达式、作用域和隐藏标志，见 [XLSX 定义名称目录](xlsx-extraction.md#定义名称目录)。`extract --format xlsx --name` 可解析单一本地静态范围并返回原坐标的稀疏格。回执 `input.sha256` 与 `input.bytes_hashed` 绑定本次解码字节；传入 `--expect-sha256` 可在解析前拒绝原件版本变化。用 `--max-cells` 启用单页回执，续页使用 `workbook.selection.cell_page.next_offset` 和同一 `--expect-sha256`。需要连续多页时加 `--cell-pages`，每批校验整本工作簿一次，使用 `workbook.selection.cell_pages` 中最后一项的 `next_offset` 续读。见 [名称选区合同](xlsx-extraction.md#按定义名称选取静态区域)。`office-inventory --format pptx` 读取演示关系顺序和每张幻灯片根节点的隐藏属性，不解析形状或生成正文。PPTX 要解压并核对所检查的幻灯片 XML 流。回执记录检查范围、读取字节和解码负载。用现有 `extract` 选表、选区域或选幻灯片读正文。DOCX 大纲和区块续读见 [DOCX 契约](docx-extraction.md)。

FileForge 负责可独立运行的本地探测、解析、转换和渲染。扫描或混合 PDF 的 `document.pages_needing_ocr` 列出缺少可读文本层的页，宿主可以用 `render` 取得这些页的静态图像。
OCR、模型推理、在线接口、账号鉴权和上传策略由宿主负责。 [MiWork 覆盖矩阵](miwork-coverage.md)

### 已存储内容和嵌入图像

`convert --format docx|pptx --to html` 是把**已提取的存储文本**套进静态 HTML 模板，报告
`rendering_performed:false`、`fidelity=..._not_visual_fidelity`，没有样式、分页、位置或图片重建。
PPTX→HTML 中的 `[Picture N: image content not extracted]` 是固定缺失标记，不是图片。
DOCX→HTML 可显式使用 `--include-merged-cells` 保留受支持的正文表格跨度。调用 `verify` 时传入相同选项以核对生成文件的字节。[合并单元格 HTML 合同](docx-extraction.md#html-显式合并单元格子集)

`extract-image` 容易误读：它把 PPTX/DOCX 包内**已嵌入**的图片原始字节导出为文件，报告
`fidelity=original_embedded_bytes_structure_only`、`image_decoded=false`、`ocr_performed=false`，
且受导出预算约束（数 MB 的内嵌图会被 `security_rejected` 拒绝）。它是**字节透传，不是页面渲染**。源包准入遵循同一 `--ooxml-compatibility` 策略；兼容处理发生省略时，报告 `lossy_partial_content` 与 `losses`，导出的图片字节本身保持原样。

`image` 子命令（需 `image-processing` feature）只处理**已经存在的位图文件**的
info/transcode/resize/crop/rotate/reencode/optimize，不接受文档作为输入。
`image pixel-diff`、`image dominant-colors` 与 `image measure-crop` 提供 PNG/JPEG/WebP/BMP/GIF 首帧的归一化像素测量、源摘要、可选差异热图和裁剪 PNG。使用 `--comparison-profile miwork` 可显式选择 MiWork 式的比较尺寸对齐，裁剪回执包含实际应用的区间和缩放。见[图像测量合同](image-measurement.md)。

### 微信桌面导出 ZIP

`wechat-export` 提供单独的有界 JSON 路线，按档案内路径区分会话，支持 `--expect-sha256` 绑定来源。已知文件名、编码、消息格式、媒体范围及错误行为见[聊天导出合同](wechat-export.md)。

## 三、存储内容报告字段

CLI 默认 `--ooxml-compatibility lossy`，成功响应**可能是显式声明的部分内容**：

| 字段 | 消费方义务 |
| --- | --- |
| `status` | 只把 `success` 当作成功；`unsupported` / `failed` 不得当作空结果 |
| `exit_code` | 以退出码为准，不要只看 stdout 是否有 JSON |
| `fidelity` | `lossy_partial_content` 表示**部分内容**，不是完整文档还原 |
| `losses` | 逐条记录被省略的结构；消费方必须检查，必要时改用 `strict` 或换用其它工具 |
| `notices` | 常规能力范围说明，适合折叠展示；不代表本次文件发生错误 |
| `warnings` | 输入相关的风险或兼容处理；如 `ooxml_compatibility_policy`、隐藏页、缓存字段等 |
| `output_sha256` | 精确产物 UTF-8 字节的 SHA-256，不是 JSON 框架、不是源文件真实性证明 |

若业务要求「任何越界结构都整体失败」，显式传 `--ooxml-compatibility strict`；库侧 `Policy::new()` 默认就是 `strict`。
详见 [OOXML 兼容策略、损失契约与临时文件排除](ooxml-compatibility.md)。

### 诊断分类与消费方迁移

报告新增 `notices` 数组（schema 1.0 的加法字段）。`capabilities.report_diagnostics` 可发现分类语义。
普通子集说明（例如 `plain_text_subset`、`docx_subset`、`pptx_subset`、`xlsx_subset`、HTML/Markdown 表示范围、`verification_scope`）移入 `notices`；外部引擎的受信输入要求和通用排版范围也放在这里。原始文本输出不再把这些常规说明打印成 stderr 警告，JSON 仍保留说明。
`warnings` 保留实际风险，`losses` 保留源内容的省略/变换，`diagnostics` 表示失败原因。能力说明减少不意味着保真度提高；必须同时检查 `fidelity` 和 `losses`。HTML/Markdown/表格转换会保留提取阶段的 `lossy_partial_content`，不会用目标表示名称覆盖它。
消费方应兼容缺少 `notices` 的旧报告，并容许新字段；如之前按通用 warning code 渲染说明，改为同时读取 `notices`。这也适用于库的 `Report` 和统一 `DocumentText`。

## 四、存储内容读取的输入范围

| 输入 | 状态 |
| --- | --- |
| DOCX / XLSX / PPTX | 仅 Transitional OOXML 的**已声明子集**，且为存储内容而非可见内容 |
| CSV / TSV / 纯 UTF-8 文本 | 支持，需显式指定格式 |
| Markdown | 只按 UTF-8 纯文本读取，不解析 Markdown 语义 |
| PNG / JPEG / WebP | 仅 `image` 子命令处理已有位图（需 feature） |
| BMP / GIF | `image` 的三个测量命令接受 BMP 和 GIF 首帧（需 feature） |
| PDF | 提取文本层（页级文本、页数、`pdf_type`、`needs_ocr`） |
| 旧 `.doc` / `.xls` / `.ppt`（OLE2） | 支持存储文本/单元格/幻灯片文本；无版式、样式、宏、OLE 对象 |
| ODT / ODS / ODP | 支持 `content.xml` 正文；无版式、样式、公式求值、绘图 |
| RTF | 支持正文文本；无字体、表格结构、字段求值、嵌入对象 |
| EPUB | 支持按 spine 顺序读取正文；无样式、图片、渲染 |
| 加密 PDF / 加密 ODF / 受保护 OOXML / OOXML Strict | 拒绝，不尝试解密（`encrypted_document` / `encrypted_pdf` 等） |

扩展名不决定容器。伪装成 `.xlsx` 的非 ZIP 文件会得到 `ooxml_container_mismatch`（exit 3），
而不是被当成表格读取。伪装成 `.docx` 的 OLE2 文件会走旧版 Office 读取路径，而不是被拒绝。
详见[格式能力矩阵](format-matrix.md)与[存储文本读取契约](stored-text-extraction.md)。
上表之外的已知缺口（XLS 日期格式、PDF 表格结构、外部引擎布局差异等）
集中记在[未完成事项与已知限制](known-gaps.md)，接入前建议先读一遍。

### 用 `document` 读取统一报告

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
  "notices": [],
  "exit_code": 0
}
```

- `format` 是**读取到的具体家族**（`odt`/`ods`/`odp`/`doc`/`xls`/`ppt`/…），
  `input.detected_format` 是**探测能证明的容器**（`odf`/`ole2`/`ooxml_word`/…）。两者不同是正常的：
  容器层无法区分 ODF 三兄弟，只有读出 `content.xml` 才知道是哪一个。
- `pages`/`needs_ocr`/`pdf_type`/`pages_needing_ocr` **只有 PDF 有值**，其余全部为 `null`/`false`/`[]`，
  不会用「页数未知但看起来像 1」这类猜测填充。
- `needs_ocr=true` 表示全篇无文本层。混合 PDF 通过 `pages_needing_ocr` 标记待识别页。
- `--json --allow-partial-pdf-pages` 可返回 `status=partial` 与退出码 5。按 `pages_undecodable` 和 `page_diagnostics` 检查缺失页，仍用 `pages_needing_ocr` 判断成功检查的无文字页。
- `--no-sections` 保留全文和诊断，省略重复的章节正文。MCP `fileforge_document` 默认省略章节，调用时需要 `accept_stored_content:true`。读取结果携带解析器的 `losses`。
- `source` 说明文本从哪条路径来（`pdf_text_layer`、`stored_legacy_text`、`stored_odf_text`、
  `stored_rtf_text`、`stored_epub_text`、`stored_body_text`、`stored_cell_values`、
  `stored_slide_text`、`decoded_utf8_text`）。**没有 `ocr`、没有 `cloud` 取值**。
- `--to text` 输出原始 UTF-8 文本；其余情况输出报告。Markdown 不是读取目标（`--to md` → exit 2），
  PDF 的分页 Markdown 用 `extract --format pdf --to md`；有框线的表格用 `--json extract --format pdf --pdf-tables`，查看 [PDF 提取合同](stored-text-extraction.md#pdf-markdown-与框线表格)。

`document` 覆盖全部可读格式，但**不改变**任何单格式的预算、校验与拒绝规则；它只是把选择权从
调用方移到探测结果。批量场景仍应使用 `batch`，并检查 `skipped`。

## 五、单文件发布与 Windows 行为

`--output-root` 与 `--output` 必须成对给出，且 `--output-root` 建议使用**绝对路径**、指向已存在的可信目录。
产物采用原子 no-replace 写入，**绝不覆盖**已有文件（重复同名返回 `output_exists`）。

Windows/macOS 上成功发布返回 `output_published_not_durable`（exit 1）：
文件已写出并完成 sync，但**目录持久性未确认**。消费方不能只看退出码判断失败，
应检查 `publication.sha256`、产物是否存在与内容，并自行决定 fsync/校验/对账。
未知结果需要对账，不要盲目重试或删除目标。见[原子输出](atomic-output.md)。

`--output-root` 使用相对路径会返回 `output_io_error`；这是路径解析限制，不是产物生成失败。

## 六、提取和文本转换的预算与不可变性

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
| 5 | 支持该状态的路线返回部分结果，仍需逐项验证，以子命令合同判断可用范围 |
| 6 | `verify` 字节不一致 |

## 八、反模式

- ❌ 把 `convert --to html` 的结果当作「文档转网页/转图片」交付给终端用户看。
- ❌ 看到 `status:success` 就认为拿到了完整文档，忽略 `fidelity` 与 `losses`。
- ❌ 用 `extract-image` 或 `image transcode` 实现「幻灯片转图片」。
- ❌ 忽略 `output_published_not_durable` 直接按 exit 1 回滚或重复发布同名文件。
- ❌ 用文件名替代能力检查。显式提取和文本转换需给 `--format`，统一文本读取用 `document`，视觉导出按 `render` 的后端表配置。
- ❌ 在批量任务里假设会自动递归扫描目录；`batch` 只处理显式输入列表，并会把临时/锁文件写入 `skipped`。
