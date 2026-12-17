# FileForge

**能力入口：[当前能力总览与调用指南](docs/capabilities.md)** · [按格式查功能](docs/format-matrix.md) · [MiWork 替换对照](docs/miwork-coverage.md)。PPTX/PPT 导出整篇或选页 PNG/JPG 已支持，使用 `render`；存储内容转换使用 `convert`，两者目标格式范围不同。

面向智能体和应用的独立 Rust 文件工具。FileForge 提供有界文件探测、Office/PDF 存储内容读取、结构转换和产物核对。`render` 通过本地引擎生成 Office/PDF 页图，`reformat` 执行显式文档转换。OCR、模型推理和线上接口由宿主负责。 [与 MiWork 的能力对照](docs/miwork-coverage.md)

[![FileForge 产品能力全景：已实现子集、实验性能力与尚未实现的方向](docs/assets/images/01-fileforge-panorama-v2.png)](docs/assets/images/01-fileforge-panorama-v2.png)

> 图示记录早期能力。当前 CLI 提供受信输入渲染，具体路线见下方及 `capabilities`。点击图片可查看原图。

<a id="当前能做什么"></a>

## 一、当前能做什么

- 按文件前缀识别 PNG、JPEG、GIF、WebP、PDF、ZIP、GZIP、OLE2（旧版 Office）和 RTF，以及候选 UTF-8 文本，不依赖扩展名。
- ZIP 目录可在 OOXML 三家族之外进一步结算出 OpenDocument（`odf`）与 EPUB（`epub`）；OLE2 目录可结算出 `legacy_word`/`legacy_spreadsheet`/`legacy_presentation`。
- PDF 探测附带可选[头部版本证据](docs/pdf-inspection.md)，仅检查既有前缀前 9 字节；探测本身不提取正文、不渲染、不验证文档或扫描安全性。正文读取是另一条显式路径（见下）。
- 在指定输入根目录下读取普通文件：非 ZIP 最多探测 8192 字节；ZIP 在严格预算内读取目录、本地头与标准非 ZIP64 data descriptor，不解压或计算载荷 CRC。
- **PDF 文本层提取**（`extract --format pdf`）：纯 Rust 解析对象、xref 表/xref 流/`/Prev` 链/对象流，`FlateDecode`（含 PNG predictor）、`LZWDecode`、`RunLengthDecode`、`ASCIIHex`、`ASCII85`，`ToUnicode` CMap、CID 宽度表，按未缩放文本空间判定词距与换行；返回页级文本、页数、`pdf_type`（`text_based`/`scanned`/`mixed`）与 `pages_needing_ocr`。可用 `--to md` 输出分页 Markdown，或用 `--json --pdf-tables` 提取闭合框线表格及合并单元格。纯文字路径不做表格分析；不渲染、不 OCR，`/Encrypt` 一律拒绝。[PDF 提取契约](docs/stored-text-extraction.md#pdf-文本层)
- **旧版 Office 存储文本提取**（`extract --format doc|xls|ppt`）：OLE2/CFB 容器 + Word 97 片段表、BIFF8 记录流（含 SST 跨行分段与 RK 解码）、PowerPoint 记录树（只取幻灯片容器内的文本原子，跳过母版/备注）。无版式、样式、宏与 OLE 对象。
- **ODF / RTF / EPUB 存储文本提取**（`extract --format odt|ods|odp|rtf|epub`）：ODF 读 `content.xml`（`text:s`/`tab`/`line-break` 有明确字符含义，表格按制表符展开，批注与修订不入正文）；RTF 按控制字状态机跳过字体表/样式表/图片/域指令等目的地，`\uN` 与 `\'hh` 两种转义都支持；EPUB 按 OPF spine 顺序读章节正文。三者都不渲染、不取图、不联网。
- **统一读取命令 `document <input> [--to text]`** 按容器路由到本地读取器，返回文本、来源、章节及页码证据。PDF 可用 `--json document INPUT --pages 1,3-5` 读取原始页码对应的正文，再用 `--allow-partial-pdf-pages` 保留可读页和失败页诊断。 [存储文本读取契约](docs/stored-text-extraction.md)
- 可选 `inspect --sha256` 在同一安全打开句柄上流式计算完整输入字节的 SHA-256；默认关闭，不提供文件快照或真实性认证。
- 根据 ZIP 包标记报告三个 OOXML 家族候选，不能据此确认 DOCX/XLSX/PPTX 或文件完整性。
- 输出带 schema 版本、任务 ID、能力说明、警告、诊断和退出码的 JSON 报告。
- 对显式文件列表做有界并发探测，并保持结果顺序。
- 将显式选定 XLSX 工作表/矩形的已存储值转换为 CSV/TSV/HTML；也可显式 `--all-sheets` 生成包含 hidden/veryHidden 表的单个离线 HTML；不计算公式，缺失缓存拒绝，CSV/TSV 默认拒绝公式式文本。
- 成功转换返回精确产物字节的 SHA-256；JSON 用 `output_sha256`，raw 模式通过 stderr 确认，文件发布回执用 `publication.sha256`；不代表来源认证或持久性。
- 转换默认写 stdout；可显式使用 `--output-root DIR --output LEAF` 启用实验性 Linux / Windows 本地 NTFS / macOS 本地 APFS 原子不覆盖文件保存，文件模式只返回元数据报告；需要受支持的内核/文件系统；macOS 要求启用所有权检查、当前有效用户拥有且不可组/全局写入、无扩展 ACL 的输出根，[4cf17fc CI](https://github.com/xjfyt/FileForge/actions/runs/41780372093) 的 APFS 专项、macOS workspace/corpus 作业已通过（该提交整次 Rust CI 已成功，不代表后续修改已验证）；Windows 已通过 [c31e4d1 原生 CI](https://github.com/xjfyt/FileForge/actions/runs/41779028928)，仍为实验性；Windows/macOS 确认发布仍返回未验证目录持久性（退出 1），未知发布结果不能重试，详见[输出边界](docs/atomic-output.md)。
- 显式 `plan --format text|csv|tsv --to html|md`，以及 CLI `plan --format csv|tsv --to csv|tsv` 复用已有有界转换器完整验证后丢弃产物；只返回报告，不输出正文、产物或文件。CSV/TSV Markdown 和重编码固定使用默认公式式文本拒绝策略，不开放 preserve；MCP plan 同样支持这十条显式路线。未指定格式不猜测路线，其他路线仍返回 `unsupported`。
- 使用显式 CSV/TSV 方言读取有界表格。CLI 可选择 UTF-8、UTF-16LE/BE、GBK、GB18030，以及逗号、分号、制表符或竖线。 [读取契约](docs/delimited-extraction.md)
- 显式提取受限 Transitional XLSX 的稀疏单元格、公式文本、共享/数组公式元数据、合并范围、数字格式声明与已有缓存，可按工作表/区域选择输出，严格限制解压量；不填充合并格、不展开或计算公式、不解析有效样式或显示值。

- 显式提取 DOCX 已存储正文段落和简单矩形表格，返回结构块、文本、有限 Markdown 和惰性超链接元数据（不访问目标或生成实时链接）；另保留有限编号/主样式声明，不解析样式继承或可见性，不生成列表标签；可用 `--to text|md` 选定 raw/JSON 输出或实验性不覆盖文件保存，附精确内容 SHA-256；不支持的内容使整个提取失败。

- 显式提取 PPTX 本地段落、简单表格及声明为 PNG/JPEG 的内部图片引用（不验证图片载荷、不解码/导出/OCR），按 presentation 关系顺序保留空白/隐藏页；不合并母版/版式文字，不解析可见性/继承，不渲染，局部不支持内容整体失败；`--slides 1,3-5` 可在完整解析后按源序号筛选（不是隐私/预算边界），`--to text` 可选 raw/JSON 或实验性不覆盖文件输出，保留固定页/图片标记并提供精确内容 SHA-256。

- **真实 Office 语料兼容策略**：`--ooxml-compatibility <strict|lossy>`（CLI 默认 `lossy`，library 默认 `strict`）。lossy 只省略已声明且不含正文文本的扩展/元数据与惰性外部关系，逐项写入 `report.losses`、降级 `fidelity=lossy_partial_content`；含正文的未知结构仍整体失败，安全检查一律不放宽。另默认按叶子文件名自动排除 `~$`、`.~`、`.tmp/.part/.swp`、`Thumbs.db` 等临时/锁文件：单文件返回 `transient_file_excluded`，`batch` 写入 `skipped`，`--include-transient` 可显式关闭。全程不移动、改名或删除文件。详见[兼容策略契约](docs/ooxml-compatibility.md)。

- 可选 `image-processing` 提供有界静态 PNG/JPEG/WebP 处理子集，包括受限 PNG 变换及显式图片转码；`native-webp` 额外启用原生 WebP 编码并隐含 `image-processing`。这不是音视频解码、动画处理或任意图片格式支持，具体色型、metadata、尺寸与损失边界见[图片工作流](skills/fileforge/references/images.md)。
- **默认构建不启用 `image-processing`、`native-webp` 或 `mcp`。** 可选 MCP 提供十个只读工具，包括统一读取 `fileforge_document` 和 PDF 页数查询 `fileforge_document_info`。已开始的同步核心工作在请求取消后仍占用 worker，直到完成。 [构建方式](#快速开始) · [MCP 合同](docs/mcp-stdio.md)

**尚未实现：** 任意格式互转、音视频解码、通用归档提取、完整二进制/OOXML 结构验证、自动精确 Office 子类型识别、通用跨平台输出文件、通用硬超时及执行中工作的强制取消。文件探测已有 Unix 与 Windows 实现；c31e4d1 的 Windows 原生 CI 已通过（不代表所有后端/未来提交均通过），其他平台拒绝探测。Windows 仅接受盘符根目录，拒绝 UNC 和 reparse point；盘符可能映射到网络，未验证网络后端行为。优先使用相对输入路径，绝对输入路径必须与解析后根目录的词法拼写匹配。具体边界见[格式矩阵](docs/format-matrix.md)和[风险清单](docs/risks.md)。

常规能力范围放在 `notices`，实际风险、内容损失和失败分别在 `warnings`、`losses`、`diagnostics`。消费方迁移见[集成契约](docs/integration-contract.md#诊断分类与消费方迁移)，本轮本体修复与实测见[质量复测记录](docs/quality-validation-20261110.md)。

**Office → PNG、JPG 或 PDF** 使用 `render`。调用方显式选择 WordCraft、DeckCraft 或 LibreOffice。已有 PDF 可直接选 Poppler 生成页图。默认一次导出全部页面，可省略 `--pages` 或传 `--pages all`；指定页码可导出子集。结果包含 `pages_selected`、页码、像素尺寸、SHA-256 和 `manifest.json`。传入 `--trusted-input` 后，引擎以调用方权限执行。 [渲染路线](docs/integration-contract.md#二页图与-pdf-渲染)

XLSX 使用 LibreOffice 时可用 `--sheet "表名" --range B2:D8` 打印可见工作表或区域。Linux 和 macOS 的引擎安装、格式回归、进程清理和资源测量步骤见 [本地跨平台验收](docs/platform-local-validation.md)。

```powershell
fileforge --root C:\docs --json render demo.pptx --backend deckcraft `
  --office-exe C:\tools\deckcraft-cli.exe --poppler-bin C:\tools\poppler\bin `
  --output-dir C:\out --trusted-input --pages 1,3-5 --max-side 1600
```

`reformat` 可把旧版 Office 升级成对应 OOXML，或在 DOCX、Markdown、HTML 和 TXT 间走明确的转换路线。文本型 PDF → DOCX 仅重建存储文字。 [格式转换](docs/integration-contract.md#office-格式转换)

FileForge 自带可编辑文档互转和 Markdown AST 输出。使用 `fileforge reformat report.md --from md --to docx --output-dir out` 将 Markdown 转成 Word，其中 `out` 是已存在的输出目录。相对资源受主文档目录约束，转换回执报告内容和资源损失。 [原生转换合同](docs/integration-contract.md#原生文档转换)

按需启用 Rust Word/PPTX 排版和静态 HTML → Word。Linux 可独立安装 ONLYOFFICE x2t 处理旧 Office 升级。 [桌面组件与构建方式](docs/desktop-office-runtime.md)

<a id="架构边界"></a>

## 二、架构边界

CLI 与可选只读 MCP 复用 Rust 核心，但暴露的能力范围不同。Skill 提供使用指导，不是另一个运行时或解析引擎。

[![FileForge 软件架构：CLI 与可选只读 MCP、共享 Rust 核心及独立监督器实验](docs/assets/images/02-fileforge-architecture-v2.png)](docs/assets/images/02-fileforge-architecture-v2.png)

> 图中 MCP 为早期示意。当前提供十个只读工具，包括统一文档读取和 PDF 页数查询。视觉输出和外部引擎转换使用独立 CLI 命令。 [MCP 合同](docs/mcp-stdio.md)

代码边界见 `crates/fileforge-cli`、`crates/fileforge-core` 与可选 `crates/fileforge-mcp`；完整合同见[架构说明](docs/architecture.md)、[只读 MCP](docs/mcp-stdio.md)和[提取隔离提案](docs/decisions/ADR-0002-extraction-containment.md)。

<a id="一次转换与核对如何运行"></a>

## 三、一次转换与核对如何运行

支持路线先校验显式参数、安全打开输入并完成有界解析，再生成所选表示。`verify` 是独立只读命令，不是自动附带在每次转换后的完整质量验收。

[![FileForge 表格转换与核对流程：安全打开、有界解析、输出及独立的精确字节比较](docs/assets/images/03-convert-verify-flow.png)](docs/assets/images/03-convert-verify-flow.png)

> **可靠性边界**：图中“生成完整内容”仅指受支持路线的所选产物，不是源文档无损还原。`verify` 按相同选项重新生成，与候选文件逐字节比较；一致不代表语义或视觉等价。打开、解析或预算错误另行失败，不是普通“不一致”；文件发布仍受平台、持久性与不覆盖约束。

更多图示解释与来源见[图解总览](docs/01-visual-atlas.md)和[图片资产记录](docs/assets/README.md)。原始 A–D 均未整体验收完成，以[验收清单](docs/milestone-acceptance.md)为准。

<a id="快速开始"></a>

## 四、快速开始

需要 Rust stable 工具链与 Cargo。尚未声明并验证最低 Rust 版本；锁文件纳入版本管理。

```sh
cargo build --workspace --locked
cargo run --locked -p fileforge-cli -- --json capabilities
cargo run --locked -p fileforge-cli -- --json formats
```

默认 CLI 不启用 `image-processing`、`native-webp` 或 `mcp`。按需选择本地构建（后一次构建会替换同一 debug 路径的二进制）：

```sh
# PNG/JPEG/WebP 图片子集；oxipng/libdeflate 需要目标 C 编译工具链，WebP 默认编码器本身为纯 Rust
cargo build -p fileforge-cli --features image-processing --locked
# 只读 MCP，不自动启用图片处理
cargo build -p fileforge-cli --features mcp --locked
# 图片 + 原生 WebP 编码 + MCP；native-webp 隐含 image-processing
cargo build -p fileforge-cli --features native-webp,mcp --locked
```

`image-processing` 已通过 oxipng → libdeflater → libdeflate-sys 编译 libdeflate C 代码，因此需要目标平台的 C 编译器/归档工具；“默认 WebP 编码器为纯 Rust”不等于整个图片构建无 C 依赖。`native-webp` 在此基础上再加入 libwebp/sharpyuv C 代码。MSVC 目标需要匹配架构的 C/C++ Build Tools 与 Windows SDK，macOS 需要 Xcode 命令行工具/SDK，Linux 需要相应 C 工具链；交叉编译仅安装 Rust target 不够。见[图片原生依赖与排查](docs/png-optimization.md#图片构建的原生依赖与排查)。运行 `capabilities` 核对当前二进制的能力。以上仅构建，不自动安装到 PATH；Linux/macOS 的 debug 路径是 `target/debug/fileforge`，Windows 为 `target/debug/fileforge.exe`。GitHub 六目标流程定义默认与 MCP 变体，均未启用图片特性；图片检查工作流单独构建 full-feature smoke。GitHub 支持手动构建六目标，匹配工作区版本的标签在第三方分发审查通过后生成 Release，见[六目标状态](docs/six-target-build.md)与[图片检查配置](.github/workflows/image-features.yml)。

也可选择仅用于本地的小体积 `release-small` 构建。它继承默认 release，仅设置 `strip = "symbols"`，不额外启用 LTO，不改变优化级别、目标 CPU、panic 策略或输入/输出预算。它不会自动启用图片或 MCP；需要时在构建命令中添加上文相应的 `--features`。

```sh
cargo build -p fileforge-cli --profile release-small --locked --offline
./target/release-small/fileforge --version
./target/release-small/fileforge --json capabilities
```

以上运行路径用于 Linux/macOS；Windows 使用 `target\release-small\fileforge.exe`。`--offline` 要求依赖已缓存，不表示运行时网络隔离；显式 `--target` 或 `CARGO_TARGET_DIR` 会改变产物位置。同一 target 目录内后续不同 feature 构建会替换同一路径的可执行文件，需重新核对能力，或为各变体使用独立目录。

**strip 的代价是诊断能力下降：** 符号表及调试信息会按平台支持移除，回溯、调试和性能分析可能只剩地址或 `<unknown>`。需要排错时用默认 release 重现；另一次构建不能保证地址相同，精确符号化需同一构建的匹配符号及二进制身份。体积节省与运行耗时依平台、工具链及 feature 而异，不保证更快或固定缩小比例，也不是安全加固。本地 Linux 构建/普通样本结果不代表其他平台、六目标、最低系统或完整功能验收；应验证实际采用的产物。详见[小体积构建与诊断限制](docs/six-target-build.md#七可选的本地小体积构建)。此选项不改变现有 release 工作流、分发暂停或许可门禁，不产生可下载发行包。

以下示例适用于 Linux/macOS shell：

```sh
mkdir -p /tmp/fileforge-demo
printf 'hello FileForge\n' > /tmp/fileforge-demo/example.txt
cargo run --locked -p fileforge-cli -- --root /tmp/fileforge-demo --json inspect example.txt
cargo run --locked -p fileforge-cli -- --root /tmp/fileforge-demo --json batch example.txt missing.txt --jobs 2
cargo run --locked -p fileforge-cli -- --root /tmp/fileforge-demo --json plan example.txt --format text --to html
printf 'name,value\nexample,001\n' > /tmp/fileforge-demo/table.csv
cargo run --locked -p fileforge-cli -- --root /tmp/fileforge-demo --json extract table.csv --format csv
cargo run --locked -p fileforge-cli -- --root /tmp/fileforge-demo --json plan table.csv --format csv --to md
```

`batch` 示例故意包含不存在的文件，预期退出码为 `5`。两个显式 `plan` 示例预期为 `0`，仅验证并返回报告，不生成产物；省略 `--format` 的规划不会自动选择路线。上述 `cargo run` 未传 feature，运行的是默认 CLI，不继承前一次可选特性构建。

想在浏览器里体验，可运行 `./demo/start.sh` 打开 [Streamlit Demo](demo/README.md)。它提供文件选择 / 上传、基础预览、FileForge 读取、解析、转换与下载；PPTX/Office 页图接入已有 `render` 路线，可选页导出 PNG/JPEG，多页打包下载。基础预览保持轻量，渲染仅在显式转换时调用已配置的本地引擎。

<a id="cli-契约"></a>

## 五、CLI 契约

全局选项：`--json`、`--root <目录>`（默认 `.`）、`--max-bytes <字节>`（默认 67108864，即 64 MiB，必须大于 0）。

| 命令 | 用途 | 关键限制 |
| --- | --- | --- |
| `capabilities` | 报告真实能力和限制 | 明确转换路线、核对范围与平台约束，不代表通用格式验证 |
| `formats` | 列出前缀格式及 OOXML 家族候选 | 不代表转换或完整验证支持；另列显式提取方言 |
| `extract <input> --format csv\|tsv` | 提取完整 UTF-8 表格到报告 | 必须指定方言；4 MiB 输入、10000 行、每行 256 列、每格 64 KiB；不推断类型或表头 |
| `extract <input> --format text` | 完整有界 UTF-8 报告；非JSON为ASCII化JSON，不是raw text | 去最多一个首BOM并记录；拒绝指定控制字符；[契约](docs/plain-text.md) |
| `convert/verify <input> --format text --to html\|md` | 惰性离线 HTML/围栏 Markdown；convert 可不覆盖发布，verify 仅只读核对 | 不猜编码/执行指令；4MiB输入/16MiB产物；[契约](docs/plain-text.md) |
| `extract <input> --format xlsx [--sheet <名称> 或 --sheet-index <序号>] [--range A1:D20]` | 提取受限 XLSX 的已存储工作表数据，选择仅过滤输出 | 4 MiB 输入、32 MiB 总解压、32 工作表、100000 单元格；不计算、不渲染；[完整边界](docs/xlsx-extraction.md) |
| `extract <input> --format docx [--to text\|md]` | 提取已存储正文，不是可见/渲染文本 | 4 MiB 输入；段落和简单表格；继承的隐藏文字可能被包含，生成的列表标签可能缺失；[完整边界](docs/docx-extraction.md) |
| `convert <input> --format xlsx --sheet-index <序号> --to csv\|tsv\|html` | 单张表的已存储值转换，可选名称、区域和文本策略 | 矩形/输出预算与损失见[XLSX 转换](docs/xlsx-table-conversion.md)；必须明确选表 |
| `convert <input> --format xlsx --to html --all-sheets` | 全工作簿源序离线 HTML；支持同参数 `verify`、可选统一 range | **包含 hidden/veryHidden 数据**；合计矩形 100000 格；[契约](docs/xlsx-table-conversion.md#五显式全工作簿离线-html) |
| `convert <input> --format xlsx --to md --sheet-index N` | 单表 GFM 文本表格，支持同参数 `verify`，可选 range/值策略 | 默认拒绝公式式文本，含负数文本；隐藏表仍输出；非提示注入净化；[契约](docs/xlsx-table-conversion.md#六选定工作表--保守-markdown) |
| `convert <input> --format xlsx --to md --all-sheets` | 全工作簿源序 GFM，统一 range/值策略及精确 verify | **包含 hidden/veryHidden 数据**，共享100000格/16MiB；[契约](docs/xlsx-table-conversion.md#七全工作簿--保守-markdown) |
| `convert <input> --format csv\|tsv --to md` | 全文件转义 GFM 表格，支持同策略 `verify` | 参差行补空格有损，原 row_widths 仅在元数据；默认拒绝负数等公式式文本；[契约](docs/delimited-conversion.md#csvtsv--保守-markdown) |
| `extract <input> --format pptx [--slides 1,3-5] [--to text]` | 幻灯片本地已存储文本 | 空白/隐藏页保留；母版/版式文字不合并；不是完整或可见文本；[契约](docs/pptx-extraction.md) |
| `inspect <input> [--sha256]` | 探测一个普通文件，可选完整输入哈希 | 路径位于根目录内，不允许输入路径含 `..` 或符号链接组件 |
| `plan <input> --to html\|md --format text\|csv\|tsv`；另 `--format csv\|tsv --to csv\|tsv` | 完整有界验证后丢弃产物；只返回报告、不写文件 | 不猜格式；CSV/TSV Markdown 与重编码不开放 preserve；[文本计划](docs/plan-plain-text.md)、[表格 Markdown 计划](docs/plan-delimited-markdown.md)、[CSV/TSV 重编码计划](docs/delimited-conversion.md#cli-只读重编码规划) |
| `convert <input> --format csv\|tsv --to csv\|tsv` | 显式分隔符转换或同方言规范化 | UTF-8 无 BOM、全字段引用、CRLF 记录；默认拒绝公式样文本（包括负数文本），不静默改值；[合同](docs/delimited-conversion.md) |
| `convert <input> --format csv\|tsv --to html` | 转换为独立 UTF-8 HTML 表格 | 默认 stdout；`--json` 返回报告和 html 字段；可选受限 Linux/Windows/macOS 实验性文件保存；[完整边界](docs/html-conversion.md) |
| `extract <docx> --format docx --include-pictures` | 显式正文 inline 图片引用、固定缺失占位；`extract-image --format docx` 可导出单图 | 仅严格内部 DrawingML 子集，默认与HTML路线不变；[契约](docs/docx-extraction.md#显式正文-inline-图片引用与原图导出) |
| `extract-image <pptx> --picture N --output-root DIR --output NAME` | 单个内嵌 PNG/限定 baseline JPEG 原字节到明确文件，原子不覆盖 | 受限结构检查（PNG含CRC），不解码/净化；隐私与下游解码风险见[契约](docs/pptx-extraction.md#单张内嵌-png-原始字节导出) |
| `convert <input> --format pptx --to html [--slides 1,3-5]` | 按源页序的离线文本/表格 HTML，图片为固定缺失占位；支持同路线 `verify` | 包含隐藏/空白选中页；不还原布局/主题/视觉；[契约](docs/pptx-extraction.md#pptx--独立离线-html) |
| `convert <input> --format pptx --to md [--slides 1,3-5]` | 源页序围栏段落、转义 GFM 表格、固定图片占位；支持同参数 `verify` | 包含隐藏/空白页；非视觉还原、不净化提示注入；[契约](docs/pptx-extraction.md#pptx--保守-markdown-文本子集) |
| `convert <input> --format docx --to html` | 正文段落与简单表格到离线独立 HTML；支持同路线 `verify` | 全部文本转义，无活动外链或嵌入，不恢复分页/样式/编号；[契约](docs/docx-extraction.md#docx--独立离线-html) |
| `verify <input> --format <format> --to <format> --against <artifact>` | 只读重生成受支持路线并逐字节核对已有文件，不发布产物 | 19 个源/目标组合及路线选项见[合同](docs/architecture.md#十五确定性转换产物核对)；XLSX 明确选表或仅对 HTML/MD 显式 all-sheets；不是语义/视觉/Office 验证 |
| `batch <inputs...> --jobs <n>` | 批量探测 | 1–1024 个显式输入，1–32 个请求工作线程；不递归扫描；临时/锁文件进入 `skipped` |
| 全局 `--ooxml-compatibility <strict\|lossy>` | 切换 OOXML 准入策略 | CLI 默认 `lossy`；`strict` 保持历史 fail-closed 子集；[契约](docs/ooxml-compatibility.md#策略对照) |
| 全局 `--include-transient` | 关闭临时/锁文件自动排除 | 默认排除；显式放行后仍走正常内容检查；[契约](docs/ooxml-compatibility.md#临时文件) |

未指定输出文件时，`convert` 普通模式的 stdout 只有完整转换内容，处理失败时保持为空，诊断写 stderr。`--json` 模式正常输出一份 JSON 文档到 stdout；应用错误也以 JSON 报告。`--help`/`--version` 仍为文本。无法写 stdout 时，只能向 stderr 输出错误并退出 `1`，不能保证有完整 JSON。普通文本模式仅供阅读，自动化应解析 JSON。

| 退出码 | 含义 |
| --- | --- |
| `0` | 探测、子集提取、支持的转换/规划、verify 字节相等或能力/格式查询成功；探测成功不表示文件有效 |
| `1` | I/O 或内部错误；全失败 batch 中存在非安全错误 |
| `2` | 参数、批量边界或提取语法错误 |
| `3` | 输入探测成功，但没有显式支持的转换路线；或 CSV/TSV 输入不是有效 UTF-8、OOXML 特性不受支持、临时/锁文件被排除（`transient_file_excluded`）、扩展名与容器不符（`ooxml_container_mismatch`） |
| `4` | 安全策略拒绝，包括提取预算超限、不支持/含歧义/超预算的 ZIP 元数据；或 batch 全部为安全拒绝（兼容策略不放宽此项） |
| `5` | batch 部分成功、部分失败 |
| `6` | verify 完整比较后字节不匹配；不是读取/解析/预算失败 |

OOXML 提取输入上限为 `min(--max-bytes, 4 MiB)`（`strict`）或 `min(--max-bytes, 64 MiB)`（`lossy`，CLI 默认）；`--max-bytes` 只降低不提高。CLI 序列化 JSON（含最终换行）上限为 16 MiB。`strict` 下语法或预算失败不返回部分表格/工作簿/文档；`lossy` 成功时是**显式声明的部分内容**（`fidelity=lossy_partial_content` + `losses`），不是完整还原，含正文文本的未知结构仍整体失败。完整解析不保证 stdout 写入原子性。方言、编码、报告和数据保留规则见[CSV/TSV 提取](docs/delimited-extraction.md)、[XLSX 子集提取](docs/xlsx-extraction.md)、[DOCX 正文子集提取](docs/docx-extraction.md)与[OOXML 兼容策略](docs/ooxml-compatibility.md)。

批量结果中的每项有独立退出码，整体退出码不可代替逐项判断。JSON 路径可能是 UTF-8 字符串或操作系统相关的原始路径编码对象，不能假定始终为字符串；当前 schema 为发布前契约。详情见[架构与报告契约](docs/architecture.md)。

<a id="xlsx-表格转换"></a>

## 六、XLSX 表格转换

```sh
cargo run --locked -p fileforge-cli -- --root ./inputs convert book.xlsx --format xlsx --sheet-index 1 --range A1:D20 --to html
```

默认必须明确选择一张表；或用 `--to html --all-sheets` 包含所有隐藏/veryHidden/空表。可选范围不是隐私边界，不默认选第一张。完整工作簿仍先解析，矩形限 10000 行、1024 列、100000 格，内容 16 MiB、JSON 32 MiB。公式只使用已有缓存，不计算；CSV/TSV 默认拒绝可能执行的公式式文本。默认 stdout；可选 `--output-root DIR --output LEAF` 实验性 Linux / Windows 本地 NTFS / macOS 本地 APFS 不覆盖文件保存，文件模式返回含发布/持久性状态的元数据，不重复内容。格式/合并/公式表达式会丢失，见[XLSX 表格转换契约](docs/xlsx-table-conversion.md)。

<a id="可选-sha-256"></a>

## 七、可选 SHA-256

```sh
cargo run --locked -p fileforge-cli -- --root /tmp/fileforge-demo --json inspect example.txt --sha256
```

仅 `inspect` 支持此开关；默认探测仍不读取全文。哈希成功时增加 `input.sha256`（小写十六进制）和 `input.bytes_hashed`；失败或未启用时省略。哈希遍历从头到 EOF，实际内容上限为 `--max-bytes`（默认 64 MiB），另最多读取 1 字节发现超限；原有探测读取量额外计入 I/O，不在此预算内。输入并发改写可能使大小、探测和哈希不同步。完整契约见[架构文档](docs/architecture.md#三可选完整输入-sha-256)。

<a id="开发检查"></a>

## 八、开发检查

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

[测试指南](docs/testing.md)列出覆盖范围和待补充项。[CI 配置](.github/workflows/ci.yml)在 Linux、macOS、Windows 运行测试，Linux 另做格式和 Clippy 检查。[c31e4d1 CI](https://github.com/xjfyt/FileForge/actions/runs/41779028928) 全部作业通过，包括 Windows 原生 NTFS 输出与 CLI 测试；这不代替后续提交或未覆盖平台的验收。

[GitLab 六平台构建](.gitlab/ci/README.md)由版本标签触发，包含 Runner 接入、签名、分发审查与制品说明。

<a id="文档导航"></a>

## 九、文档导航

- [图解总览：能力全景、软件架构与转换核对流程](docs/01-visual-atlas.md)

- [架构、模块边界与 JSON 报告](docs/architecture.md)
- [格式能力矩阵](docs/format-matrix.md)
- [存储文本读取契约（PDF 文本层 / 旧版 Office / ODF / RTF / EPUB / document）](docs/stored-text-extraction.md)
- [未完成事项与已知限制（渲染/OCR/解密边界、各格式缺口与优先级）](docs/known-gaps.md)
- [CSV/TSV 提取、预算与报告](docs/delimited-extraction.md)
- [XLSX 子集、公式缓存、预算与报告](docs/xlsx-extraction.md)
- [CSV/TSV 分隔符转换与规范化](docs/delimited-conversion.md)
- [XLSX → CSV/TSV/HTML 表格转换](docs/xlsx-table-conversion.md)
- [DOCX 存储正文、Markdown 与限制](docs/docx-extraction.md)
- [PPTX 本地文本、页序与省略范围](docs/pptx-extraction.md)
- [ZIP/OOXML 预算、限制与 smoke 示例](docs/container-inspection.md)
- [OOXML 兼容策略、损失契约与临时文件排除](docs/ooxml-compatibility.md)
- [上游选型审计](docs/upstreams.md)
- [消费方集成契约（能力发现、部分内容、渲染边界、发布语义）](docs/integration-contract.md)
- [风险与安全边界](docs/risks.md)
- [测试与验收](docs/testing.md)
- [六目标原生产物与最低系统验证](docs/six-target-build.md)
- [分阶段路线图](docs/roadmap.md)
- [FileForge Agent Skill：当前 CLI 子集用法](skills/fileforge/SKILL.md)
- [实验性只读 MCP stdio](docs/mcp-stdio.md)

仓库提供的 Agent Skill 指导当前 CLI 用法，需要另行构建或安装 FileForge。可选 Python 样例验证器用于开发检查。

FileForge 自有源码采用 [MIT 许可证](LICENSE)。第三方依赖和嵌入资产各自保留原许可证及声明，二进制发布前执行[再分发审查](docs/license-packaging.md)。GitHub 的构建与下载入口见[发行指南](docs/github-release-design.md)。

<a id="只读产物核对"></a>

## 十、只读产物核对

```sh
fileforge --root ./inputs --json verify table.csv --format csv --to html --against table.html
fileforge --root ./inputs --json verify book.xlsx --format xlsx --sheet-index 1 --range A1:D20 --to csv --against selected.csv
```

候选必须已经存在于同一根目录下，且不能与源文件是同一文件或硬链接别名。方言、目标及 `--value-policy` 必须匹配原转换选项；XLSX 还须匹配工作表与范围；未指定范围会使用该路线默认范围。只读、不写产物；支持路线、源预算、公式缓存和损失限制与 convert 一致。核对的是当前版本重新生成的精确内容字节，不是 JSON 报告或摘要字符串，也不是任意合法 HTML/CSV 的语义等价。相等退出 0、不等退出 6，错误另行返回；两文件未加锁或做稳定快照。详见[核对契约](docs/architecture.md#十五确定性转换产物核对)。

<a id="九实验性只读-mcp-stdio"></a>

## 十一、实验性只读 MCP stdio

可选 `mcp` feature 默认关闭。构建 `cargo build -p fileforge-cli --features mcp --locked` 后，Linux/macOS 用 `target/debug/fileforge --root /absolute/trusted/directory serve mcp` 启动；Windows 用 `target\debug\fileforge.exe --root C:\trusted\directory serve mcp`。必须显式给 root（有意使用 `--root .` 亦可），不要加 `--json`。stdout 专用于协议，启动错误到 stderr。

提供十个只读工具。`fileforge_document_info` 查询 PDF 页数及可选样本。`fileforge_document` 自动识别存储文本格式，支持 PDF 文本层和旧版 Office，调用时传 `accept_stored_content:true`。`fileforge_convert` 返回显式文本路线的转换内容，`fileforge_plan` 返回路线检查报告。 [完整工具表与预算](docs/mcp-stdio.md)


`fileforge_convert` 必须明确给出 `input`、`format`、`target`，仅支持 `text|csv|tsv` → `html|md`，以及 `csv|tsv` → `csv|tsv`，合计十条路线（不支持 text→CSV/TSV）。成功时 `structuredContent.conversion.content` 返回完整生成的 UTF-8 HTML/Markdown/CSV/TSV，同一 JSON 还会出现在 MCP text content 中；`outputs` 仍为空，不返回文件发布回执或产物哈希。它复用现有转换器，CSV/TSV Markdown 与重编码固定拒绝公式式文本（含负数文本），不能指定 preserve；HTML 保持已有惰性文本语义。不支持自动探测、选区、分页、root/output 参数或其他路线。`fileforge_plan` 的报告-only 行为不变。

以下是 **MCP 客户端的工具调用及参数示例，不是 shell 命令**。输入文件须已在启动时明确授权的 root 内：

- `fileforge_convert({"input":"notes.txt","format":"text","target":"md"})`
- `fileforge_convert({"input":"table.csv","format":"csv","target":"html"})`
- `fileforge_convert({"input":"table.tsv","format":"tsv","target":"md"})`

转换输入至多 `min(启动 max-bytes, 4 MiB)`，内部生成上限仍为 16 MiB；**包含 JSON 转义后的内容和元数据的完整报告必须小于等于 128 KiB**，实际可返回产物通常远小于生成上限。超限返回 `report_limit`，不截断、不返回前缀或部分正文，也没有分页续传。核心转换失败为 `isError:true`、`conversion:null`；客户端应保留警告和损失说明，不能将成功等同视觉还原或内容可信。

**不写文件不等于不披露内容。** convert 会把整个获准输入的转换表示发送给请求它的 MCP 客户端，客户端可能保留或记录它；仅要求 inspect 或 plan 时不能擅自替换为 convert。源指令、链接样文本和 Unicode 都是不可信数据；服务端不渲染 HTML/Markdown、不访问其中的链接，转义不是提示注入防护或隐私过滤。对外分享前仍须核对内容及授权范围。客户端应重新发现工具与 `conversion_routes`、`conversion_formats`、`conversion_targets`、`conversion_limits` 等能力字段，不能继续硬编码六工具或 `conversion:false`；完整合同见[MCP 转换输出](docs/mcp-stdio.md#explicit-bounded-conversion-output)。

运行时不联网、不写文件或启动子进程，但不是 OS 沙箱。单文件 worker、64 KiB 输入行、128 KiB 序列化报告、1 MiB 响应和每会话 256 条已接纳消息上限；取消抑制响应但不停止已开始的核心读取、规划或转换计算，配额直到 worker 完成才释放。无硬超时或进程内存限制。

`fileforge_extract` 显式支持 text/csv/tsv/xlsx/docx/pptx；Office 每次请求须在打开文件前提供 `accept_stored_content:true`。它返回已存储内容子集，可能包含隐藏表/页、继承隐藏文字、过时缓存与私密链接元数据，不是可见文字、隐私过滤或提示注入净化。extract 仅接受 input、format 和 accept_stored_content，不开放选表/区域/选页、图片/页眉页脚可选模式或目标表示。extract 和显式 text/csv/tsv → HTML/Markdown 转换校验路线的输入至多 `min(启动 max-bytes, 4 MiB)`；各自核心预算继续生效，超报告上限不返回部分正文。

`fileforge_verify` 必须显式提供 `input`、`against`、`format`、`target`，只核对同十条文本路线；两个已有且身份不同的文件均须位于固定 root 内，不返回原文、不写文件。匹配保留 exit 0；完整比较不一致保留 `status:mismatch`、exit 6 和 MCP `isError:true`；读取、解析、预算等错误保留原诊断且 `verification:null`，不能混同为普通“不一致”。源文件上限为 min(启动上限,4 MiB)，已有产物为 min(启动上限,16 MiB)，报告仍限128 KiB。路径、长度和哈希仍可能披露信息；相等不是语义/视觉等价、真实性或稳定快照，也不是发布许可。见[MCP 核对合同](docs/mcp-stdio.md#explicit-exact-byte-verification)。

`fileforge_read_text` 返回有界 UTF-8 窗口，可按 `page.next_offset` 续读；`fileforge_search_text` 做大小写敏感、可重叠的字面搜索，只返回偏移，不回显搜索词或片段。两者的完整文件仍须满足启动 max-bytes，但不套用完整 extract 的 4 MiB 上限；各自窗口、扫描和报告预算不变，不验证整个文件或提供快照。read 的 JSON 转义可能触发 `report_limit`，应缩小 length 并保持同一 offset；search 的截断续查规则见[MCP 契约](docs/mcp-stdio.md)。

当前能力以实际 `fileforge_capabilities` 和对应提交的协议/原生 CI 结果为准。`7fa6a23` 的默认/MCP 六目标 CI 已通过这一历史记录只属于该 SHA，不覆盖后续修改或最低系统实机验收，见[验收记录](docs/milestone-acceptance.md)。

### CSV/TSV 生成文本 XLSX

`convert table.csv --format csv --to xlsx --output-root /trusted/output --output table.xlsx` 生成固定 Sheet1、全部明确文本单元格；必须文件发布，无二进制 stdout。保留前导零和公式式文字，不生成公式，不做类型/视觉还原。复制粘贴/再次导出仍有解释风险，特殊 OOXML 转义有消费者差异。发布前强制现有受限读取器内存回读并核对文本，超其4 MiB/节点等预算则无输出。使用相同源格式/方言执行 `verify table.csv --format csv --to xlsx --against table.xlsx`；verify 只读比较已有文件，不接纳 `--output-root/--output`；预算、参差/空字段与限制见[文本 XLSX 契约](docs/delimited-xlsx.md)。

### 大文件局部文字读取

`read-text manual.txt --offset 0 --length 65536` 只读有界 UTF-8 字节窗口，继续读取应使用报告的 `next_offset`。整文件仍受 `--max-bytes` 限制；显式增加它可允许多GB来源，单次源缓冲区始终不超过1 MiB+3。未读部分未验证，页间不是稳定快照，人类输出是ASCII转义报告。完整提取的4 MiB上限不变；见[局部读取契约](docs/text-window.md)。

### 在大文本中定位字面内容

`search-text manual.txt --literal '配置' --scan-bytes 4194304 --max-results 100` 流式返回精确字节偏移供read-text查看。硬上限16 MiB扫描、最多1000返回命中；有界KMP支持重叠与跨块，末尾坏编码不会被早期命中掩盖。截断结果用first_omitted_match_start取回，范围续读用next_offset；两者用途不同。命令行字面参数可能被本机其他进程/历史看到，范围未覆盖部分不验证且非快照；见[搜索契约](docs/text-search.md)。

### 含行内图片的 DOCX 转文字 HTML

`convert report.docx --format docx --to html --include-pictures` 显式允许已支持的正文行内图片，以固定缺图文字标记保留位置，周围段落/表格正常转换。**不含图片内容、源alt/name/URL，不渲染或解码**；默认仍拒绝图片，未知结构不跳过。verify使用同选项，文件发布仍原子不覆盖；见[模式边界](docs/docx-extraction.md#html-显式缺图兼容模式)。

## 可选 PNG CLI 候选（默认关闭）

独立候选可通过 `cargo build -p fileforge-cli --features image-processing --locked` 启用 PNG/JPEG/WebP 的 `image info/transcode` 与 PNG 专用 `reencode/optimize/rotate/crop/resize`。静态、非交错 PNG（1/2/4/8-bit 灰度与调色板，8-bit 灰度+alpha/RGB/RGBA，tRNS 仅限合法灰度/RGB/索引组合，不适用于灰度alpha/RGBA）的 info/reencode/optimize/rotate/crop/resize 现支持保留受限 sRGB/gAMA/cHRM、pHYs、tEXt；文本可能含私密信息，不是清理工具。ICC/EXIF、动画及未知块仍拒绝，image transcode PNG→PNG/JPEG/WebP 默认仍要求无附属 metadata 的 RGB/RGBA8，不接受上述灰度/索引/灰度alpha 或 tRNS；PNG→JPEG/WebP 可显式使用 `--png-common` 接受上述扩展色型、合法 tRNS 及明确 sRGB 或无颜色声明输入，丢弃并报告 tEXt、pHYs（包括打印尺寸/非方形像素纵横比）及原颜色声明，详见 [common PNG 转码](docs/png-common-transcode.md)。详见 [PNG metadata 兼容契约](docs/png-metadata-compatibility.md)。格式必须显式指定，输出仍不覆盖；另支持下述 JPEG/WebP 转码，不保证重编码后变小。原始契约见 [PNG CLI 候选](docs/proposals/png-cli-candidate.md)，当前命令与选型见 [Agent 图片工作流](skills/fileforge/references/images.md)。

### PNG 无损体积优化候选

可选 `image-processing` 的 `image optimize` 使用 oxipng，在保持原始样本（含索引）、位深、颜色类型及调色板/透明键的前提下尝试减小 PNG；成功输出保证不增大，未节省时原样返回。`--effort 0..6` 控制计算投入，不是画质。沿用严格 PNG 子集、显式路径和不覆盖发布；只有软超时，没有硬内存/时间隔离。详见 [PNG 优化契约](docs/png-optimization.md)。

### 可选 JPEG 转码候选

同一 `image-processing` feature 新增 `image info --format jpeg` 与 `image transcode`：显式质量、4:4:4/4:2:0 的 PNG→JPEG、JPEG→JPEG，以及 JPEG→PNG。支持有界 baseline 单扫描或常见 progressive，要求 JFIF 或明确 EXIF sRGB；EXIF 方向 1–8 自动应用，默认移除 EXIF/注释，支持有界 RGB matrix/TRC ICC（含常见 sRGB、Display P3、Adobe RGB）实转换为sRGB样本（JPEG嵌入目标ICC，PNG/WebP不带标签），复杂ICC、Adobe、未知 APP metadata 仍明确拒绝。JPEG 独立支持至 12,582,912 像素与16扫描，PNG原输入/resize仍限4MP；不是完整相机 JPEG 支持。RGBA 转 JPEG 必须明确背景，任何 JPEG 输出均有损且可能变大；现有 PNG optimize 保持不变。详见 [JPEG 子集、损失与验证](docs/jpeg-processing.md)。

可选 PNG 等比缩放：见 [PNG resize 合同](docs/png-resize.md)，默认 Lanczos3，默认不放大，有损重采样。

## 静态 WebP 候选（无损输出）

`image-processing` 增加静态 WebP 读取及 PNG/JPEG/WebP 无损 WebP 转码，可读有损源但不恢复已有损失。动画/ICC/EXIF/XMP 的 WebP 输入明确拒绝，透明与隐藏 RGB 回读核对，输出不覆盖且不保证变小。JPEG EXIF 方向/隐私行为、PNG resize/optimize 保持原有契约；启用图片特性后，未显式选择原生模式的 WebP 输出使用纯 Rust 无损编码（默认 CLI 构建不含图片功能）；可选 `native-webp` feature 新增显式 `--webp-mode lossy|lossless`、`--webp-quality 0..100` 与 `--webp-effort 0..6`，依赖 libwebp C 工具链；native 无损保留隐藏 RGB，有损仅验证 alpha 不变，不保证更小。见 [原生 WebP 候选](docs/native-webp.md)。见 [WebP 契约与实测](docs/webp-processing.md)。

12MP JPEG→WebP 使用独立 WebP 准入预算；大于4MP的 native effort 最多4，字节上限仍8MiB，不是硬内存/时间限制。见[大图 WebP 边界](docs/large-webp.md)。

Optional cross-format fit: `image transcode ... --max-width 1280 --max-height 1280`
resizes after supported ICC conversion/EXIF orientation, before target encoding.
No enlargement; first-batch resize output is limited to 4MP even for admitted
12MP JPEG/WebP input. Lossless output encoding does not make resizing lossless.
See [cross-format resize contract](docs/transcode-resize.md).

Optional lossy image byte targets: see [target-size search and its limits](docs/image-target-size.md). Existing transcode behavior is unchanged unless `--target-bytes` is supplied.

### Transcode geometry (candidate)

`image transcode` accepts `--crop x,y,width,height`, `--rotate 90|180|270`,
and `--flip horizontal|vertical` for PNG/JPEG/WebP sources and targets.
Coordinates are zero-based **visual pixels after EXIF orientation**, not stored JPEG
coordinates. Regardless of flag order, processing is ICC to sRGB → EXIF orientation
→ crop → clockwise rotation → flip → optional fit resize → explicit JPEG alpha
compositing → encoding. Horizontal means left/right mirror; vertical means top/bottom.

Example (output directory must already exist; output is never overwritten):

```sh
fileforge --root ./photos --json image transcode camera.jpg --format jpeg --to webp \
  --crop 100,80,1200,900 --rotate 90 --flip horizontal \
  --max-width 900 --max-height 1200 --output-root ./out --output edited.webp
```

Geometry preserves every retained decoded sample, alpha and hidden RGB. Cropping
reports `crop_discarded_pixels`; rotation/flip do not claim that a subsequent JPEG
or lossy WebP encoder is lossless. JPEG remains lossy even at quality 100, and RGBA
to JPEG still requires an explicit `--background`. Full-image crop is a geometric
no-op, not a promise of byte-identical encoding. Output may grow.

Each geometric intermediate is limited to 4096 per side and 4,194,304 pixels.
A larger admitted JPEG/WebP may first be cropped into that budget; a later resize
does not waive the geometry budget. Source admission, 8 MiB input/output limits,
ICC/EXIF policies and explicit `--png-common` metadata-loss reporting are unchanged.
JPEG density axes swap on quarter turns. This is not metadata sanitization or a
hard process-memory/time bound. Geometry flags conflict with `--target-bytes`:
size search keeps its existing contract. Existing PNG `rotate`/`crop` commands
still operate in stored PNG coordinates and retain their existing metadata policy.

Run `python scripts/check-transcode-geometry.py /path/to/fileforge` for independent
Pillow pixel checks, ordinary EXIF/alpha/no-op fixtures, no-overwrite checks and a
small timing/size comparison. Timings depend on hardware/build and are not quality
benchmarks or perceptual guarantees.

## Third-party acknowledgments

This software is based in part on the work of the Independent JPEG Group.
The acknowledgment applies to image-processing builds that include
`jpeg-encoder`. In the Nexora host runtime and full GitLab packages, run
`fileforge --licenses` to read the original IJG license and other notices.
Older packages keep these files in `licenses/`.
