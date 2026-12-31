# 测试与验收指南

<a id="标准检查"></a>

## 一、标准检查

0.0.5 宿主候选在既有 Markdown、PDF 页框和 PPTX 原页检查之外，还要核对机器能力中的 DOCX 接受和拒绝视图、只读标记、返回字段及 PPTX 字体族诊断范围和上限。Word 检查要求 `wordcraft-native` 支持 DOC/DOCX → PDF、PNG、JPG，进程内执行并要求 `--trusted-input`。运行 `python -B scripts/test_gitlab_build.py` 检查缺字段、错误声明、手动验证与分发阻断路径。标准 CLI 和 MCP 构建无需具备这两种原生 Office 渲染引擎。

可执行的宿主候选会调用 `scripts/gitlab_build.py` 中的 `audit_conversion_capability` 和 `smoke_word_pdf`。后者用不依赖指定字体的空段落 DOCX 验证一页 PDF，复核原件摘要、回执、清单、文件大小和 SHA-256，并以 `document-info` 重新读取页树。真实文档还须核对内容、字体和分页。交叉编译无法执行时，须在目标系统补验。

从 `27a2822` 保留 PDF 转 JPEG 和图片测量的定长像素切片。运行 `cargo test --locked -p fileforge-cli --features image-processing,pdf-render-native --test image_measurement --test pdf_page_artifacts`，核对透明像素合成、页图颜色、尺寸和 JPEG 输出。

在仓库根目录执行：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --target-dir target/check-default
cargo +1.99.0 test --workspace --all-features --locked --target-dir target/check-all-features
```

能力文档对照是上述 workspace 测试的一部分，单独执行：

```sh
cargo test --locked -p fileforge-cli --test capability_docs
cargo +1.99.0 test --locked -p fileforge-cli --all-features --test capability_docs
python3 scripts/check_docs.py
```

使用 `cargo test --locked -p fileforge-cli --test native_document --test capability_docs` 核对默认 `reformat` 的输出结构、相对图片、源摘要、CRLF、兼容 profile 和失败不发布。跨平台作业还需对实际二进制核对 ABI 与最终包，见[实施计划](proposals/2026-12-07-weavon-pandoc-migration.md)。

它核对[能力总览](capabilities.md)的 convert/verify、render、reformat 路线，并用实际 ODF/EPUB/RTF/OLE2 探测结果检查格式发现是否漏报。文档说明与能力报告一致仍不替代真实输入或外部引擎的行为测试。

可选 Office 组件使用 `cargo test --locked -p fileforge-cli --features word-render-native,pptx-render-native,html-word-native --test native_office` 验证。HTML 写入的样式、列表、公式与 SVG 单测随同一 feature 运行。运行目录版 x2t 可用实际旧 DOC/XLS/PPT 对照测试，命令见 [桌面 Office 转换组件](desktop-office-runtime.md)。

`native_office` 用同一份 PPTX 本地夹具验证打印页、包含隐藏页的原页选择和 PDF 导出的字体诊断，对照标准输出及清单。`cargo test --locked -p fileforge-cli --features pptx-render-native --bin fileforge font_check` 核对隐藏形状、表格、东亚字体、去重和截断。

双仓适配可使用 [CLI v1 共享夹具与向量](../contracts/cli-consumer-v1/README.md)。`consumer_contract` 运行实际 CLI，检验可稳定消费的字段、退出码和原件/产物约束。Linux 发布专项使用支持原子发布的文件系统。最低系统验收设置 `FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1`，避免将平台不支持误判为通过。

`cargo test --locked -p fileforge-cli --features image-processing --test image_measurement` 验证位图测量。BMP/GIF 用合成输入校验首帧合成色、来源摘要、尺寸拒绝及裁剪产物像素。默认构建只检查能力发现，图片 feature CI 同时运行启用构建。

PPTX 演讲者备注、出错回指和选页范围可用 `cargo test --locked -p fileforge-cli --test pptx notes_` 回归。

PDF 分页 Markdown 和框线表格可用 `cargo test --locked -p fileforge-cli --test pdf` 回归。真实文件的本机工具对照及复测方式见 [PDF 性能与效果对照](pdf-benchmark-20261112.md)。

`cargo test --locked -p fileforge-cli --features pdf-render-native --test pdf_page_artifacts` 核对原生批量页图的源序、部分成功与独立清单，以及直接编码的 JPEG 与同一光栅经 PNG 中转所得 JPEG 的字节一致性。默认构建验证原生批量路线的 feature 门控。

2026-11-23 在 Windows 上用同一构建配置对照原生 JPEG 路线。选取三份真实 PDF 合计 10 页，默认最长边和质量下交替运行新旧 Debug 构建，各测三次。三份样本的单文档渲染耗时中位数分别减少 43%、23% 和 42%。每张图的页码、尺寸和 SHA-256 一致。

2026-11-23 在 macOS 27.2.1 arm64、Apple M3 上，从 `cb0c84b` 基线与复用 Fontconfig 缓存的实现分别构建 `--release --all-features`。用 LibreOffice 26.8 开发版和 Poppler 26.05.0，对真实 DOCX、PPTX、XLSX 各一份导出首页 1000 px PNG。预热后新旧构建交替启动，各测五次，端到端中位数分别为 1.98 → 1.62、2.33 → 1.96、2.03 → 1.66 秒。另一轮 50 次渲染共核对 58 张页图，前后对应页的尺寸和 SHA-256 一致。16 份 Office 文件导出 PDF 的页数和提取文本一致。WPS 12.1.26046 本地 CLI 的页数对照与 FileForge 在 83 份 PDF 上全部一致。WPS 演示预览抽查显示相同的标题、项目符号及中文，中文字形存在差异。

更新样本目录后的 macOS 复测使用 66 份原件。整篇 PNG 覆盖五份演示的 70 页，Poppler 和 Hayro 的 JPG 各覆盖 12 份 PDF 的 75 页。两个 release 构建用同一 LibreOffice 和 Poppler 交替启动，在 1600 px 下完整导出 20 页和 10 页的两份复杂 PPTX，各测三次，端到端中位数为 7.99 → 5.96 秒和 8.17 → 7.36 秒。20 页样本的 PNG 全部字节一致。固定排版 PDF 后单独测 PNG 阶段，20、10、12 页样本各测五次，中位耗时减少 41%、14%、43%，对应 42 张 PNG 的页码、尺寸和 SHA-256 一致。

10 页演示的视觉参考由 WPS 12.1.26046 通过 macOS 打印为 PDF。按照打印 PDF 的实际幻灯片裁切框去除纸边，再用同一 Poppler 在 1200 px 栅格化两份 PDF。微软雅黑采用本机黑体回退后，10 页平均 RGB 绝对差从 7.95 降到 7.01（0–255），最后一页的渐变仍有明显差异。回退只用于演示渲染，试验中受影响的 XLSX 打印恢复为 28 页。

27 页复杂 PDF 提取到 21 张表，导出 XLSX 后逐格回读核对 868 个单元格锚点。qpdf 12.4.2 对同一份 PDF 选取第 1、14、27 页，与源页渲染的像素一致。Hayro 的有界缓存对 27 页和 14 页样本的 JPG 耗时分别减少约 4% 和 3%，前后产物字节一致。

版本一致性还可用 Python 3.11+ 标准库单独检查（不替代 Rust 编译或运行测试）：

```sh
python3 scripts/check_versions.py
python3 -m unittest discover -s scripts -p test_check_versions.py
```

该检查要求工作区版本为 `0.0.1`，成员继承工作区版本，且 Cargo.lock 的本地成员版本一致。
软件包版本与 JSON 报告 schema 是独立版本；schema 仍为 `1.0`，CLI/MCP 复用核心常量。

不要用 `cargo fmt` 自动改写来代替格式检查结果。依赖首次获取可能需要网络；`--locked` 保证不隐式改写锁文件，不能保证依赖已缓存。

默认与启用 feature 的检查必须使用不同 target 目录，尤其在多个终端或 worker 并行执行时。CLI 集成测试通过 Cargo 提供的 `CARGO_BIN_EXE_fileforge` 路径启动实际二进制；共用 target 时，不同 feature 构建会替换同一 `debug/fileforge`，导致启用 MCP 的测试误启动默认二进制。Cargo 的构建锁不能作为整个测试进程期间的产物隔离保证。不要跳过测试、降低断言或把此类失败算作通过；使用上面的独立目录重跑。并行使用不同工具链或其他 feature 组合时，也应各自选择独立目录。

<a id="当前自动化覆盖"></a>

## 二、当前自动化覆盖

核心测试包括：主要前缀签名、空/未知输入、路径遍历拒绝、扩展名与内容不一致、输入大小预算、无转换规划、符号链接/目录拒绝、批量边界与顺序及部分失败、根目录描述符在路径替换后保持原对象、8192 字节读取预算、根外绝对路径拒绝、FIFO 不阻塞拒绝。

ZIP/OOXML 核心测试包括：普通/空 ZIP、三个家族标记、扩展名误导、缺标记、重复/歧义条目、目录与本地头名称/大小不一致、标准 12/16 字节 descriptor（含 CRC 恰等于签名）、乱序目录和流式 ZIP 写入器、descriptor 字段/长度/间隙/重叠拒绝、加密/ZIP64/分卷拒绝、声明量与目录/条目预算、危险路径、截断和最大注释长度。这些测试不证明载荷内容有效。

CLI 集成测试包括：帮助/版本、真实能力列表、参数错误 JSON 与退出码、单文件报告字段、plan 不写文件、安全拒绝及部分失败批量。部分测试按平台条件编译。Windows 原生作业已在 [c31e4d1 CI](https://github.com/xjfyt/FileForge/actions/runs/41779028928) 通过；这份记录仅对应该提交和运行环境，不能以 Linux 通过或交叉编译代替其他版本的原生验收。

PDF Agent 回归覆盖元信息与内容流解码分离、选页及局部错误、原页映射和表格 XLSX 回读。`pdf_page_artifacts` 的外部工具用例可用已配置的 qpdf 与 Poppler 手动复跑。引擎预检覆盖路径发现、依赖区分和版本探测。使用真实语料时记录原件 SHA-256 及产物清单，敏感内容不写入测试日志。

`cargo test --locked -p fileforge-cli --features pdf-render-native --test pdf_page_artifacts` 验证进程内 Hayro 页图及 LibreOffice 排版到 Hayro 的接线。用合成 PDF 比对同配置 Hayro PNG 字节，校验 JPEG 可解码、页映射、源及产物摘要、`UserUnit` 与像素预算、清单和失败时的目录清理。

全功能宿主候选在原生平台运行 `capabilities --json`，逐项核对 `rendering.native_pdf` 中的 Hayro 可用性、`pdf_box_units_flag=--pdf-box-units` 和 `max_source_pages_flag=--max-source-pages`。用 `python -B scripts/test_gitlab_build.py` 验证缺项和错误参数名均能阻止候选通过。此项只约束新建宿主包，常规 CLI、MCP 与 MiWork 已安装旧版的准入规则不变。

可编辑 PPTX 选页验证幻灯片源序号、主题与布局依赖、输出 CRC、排除未选幻灯片和保留源摘要。真实对照还可用排版引擎分别渲染源页及选页产物。

本轮 macOS 复测包含关系 XML 带 UTF-8 BOM 的真实 PPTX。选取源第 1、3 页后，产物的目录回读确认两页，LibreOffice 和 Poppler 渲染所得两张 PNG 分别与源页字节一致。另一份真实 DOC 经 LibreOffice 重排为 DOCX 后，兼容模式成功返回正文，节内页码设置的省略归入 `ooxml_omitted_markup`。

版本绑定回归覆盖 CLI 和 MCP 从 PDF 元信息取摘要、按页复读成功以及源内容改变后拒绝。外部页产物测试验证旧摘要无法生成新的出图或裁页目录。

Windows 源码测试覆盖：ADS/设备名/模糊路径与 UNC 拒绝、junction 与根目录祖先 junction 拒绝、中间目录被替换为 junction 后仍读取已打开对象、根目录路径替换、非 Unicode UTF-16 文件名。junction 测试必须执行；普通符号链接测试仅在缺少相应 Windows 权限（1314）时跳过，并打印说明。

测试源文件：

- `crates/fileforge-core/src/lib.rs` 中的 `tests` 模块
- `crates/fileforge-cli/tests/cli.rs`
- `crates/fileforge-core/src/windows.rs` 中的 Windows 专用测试
- `crates/fileforge-core/src/container.rs` 中的容器测试
- `crates/fileforge-core/src/file_filter.rs`、`ooxml_compat.rs`：锁文件/临时文件识别、显式兼容策略的结构保护、文本框线性化与预算边界
- `crates/fileforge-cli/tests/ooxml_compat.rs`：6 个契约用例，覆盖 strict/lossy 对照、`losses`/`fidelity`、VML 文本框保留、坐标数字不算正文、单文件与 batch 的临时文件排除、`--include-transient`、非 ZIP 容器分类、两种策略下的 `--max-bytes` 安全预算、`capabilities` 声明

`crates/fileforge-cli/tests/docx.rs` 与 `pptx.rs` 的 `run()` 辅助函数显式传入
`--ooxml-compatibility strict`：这两套用例锁定历史 fail-closed 子集，不能因 CLI 默认
改为 `lossy` 而悄悄改变断言。新增默认策略的断言集中放在 `ooxml_compat.rs`，见
[兼容策略契约](ooxml-compatibility.md#验收)。

<a id="可选-sha-256-检查"></a>

## 三、可选 SHA-256 检查

```sh
cargo test --locked -p fileforge-core hash
cargo test --locked -p fileforge-cli --test hash
```

`crates/fileforge-core/src/hash.rs` 覆盖空输入/abc/跨缓冲区已知向量、实际读取预算加 1 字节停止、读取失败不返回部分摘要或底层敏感错误、默认关闭和安全路径拒绝。CLI 测试在 `crates/fileforge-cli/tests/hash.rs`，检查 JSON/文本字段、缺省省略、失败退出码、inspect 专用参数和能力声明。这些测试不证明并发修改时获得稳定快照；详见[哈希契约](architecture.md#三可选完整输入-sha-256)。

<a id="表格提取检查"></a>

## 四、表格提取检查

CSV/TSV 核心与 CLI 测试位于 `crates/fileforge-core/src/delimited.rs` 和 `crates/fileforge-cli/tests/extract.rs`。XLSX 核心与 CLI 测试位于 `crates/fileforge-core/src/xlsx.rs` 和 `crates/fileforge-cli/tests/xlsx.rs`。

```sh
cargo test --locked -p fileforge-core xlsx
cargo test --locked -p fileforge-cli --test xlsx
```

XLSX 合成包测试覆盖 stored/deflated、共享/内联文本和转义、命名空间前缀、稀疏坐标、公式缓存缺失/空字符串、共享跟随格先于锚点、跨表独立共享组、稀疏数组成员、缺失/重复共享锚点与范围冲突、公式组预算、合并范围 1024/1025 边界与重叠/反向/越界拒绝、合并区域不物化且保留从属值、数字格式声明/继承标志保留与样式索引/自定义 ID/计数预算检查、精确工作表/区域选择与空区域、区域外公式锚点不带缓存/样式、先全量验证再过滤、非法关系和坐标、CRC/长度、压缩流结束与尾随字节、XML/输入/解压与文本扩张预算。CLI 检查能力列表、JSON/文本输出、失败退出码、无部分工作簿、路径拒绝和输入不变。具体语义与预算见[XLSX 契约](xlsx-extraction.md)。这些测试不是完整 OOXML 验证、真实 Excel 文件兼容性认证或所有预算边界的穷举；Windows 仍需原生执行。

<a id="docx-正文子集检查"></a>

## 五、DOCX 正文子集检查

核心测试位于 `crates/fileforge-core/src/docx.rs`，CLI 测试位于 `crates/fileforge-cli/tests/docx.rs`。

正文修订视图回归覆盖 `strict` 和 `lossy` 两种策略。对同一原件核对默认拒绝、接受和拒绝视图的不同正文、源摘要及字节不变、兼容省略和诊断保留。另检查修订嵌套与移动、源摘要失配、未知视图以及混用其他路线时的拒绝。能力发现和帮助文字由 `capability_docs` 核对。

```sh
cargo test --locked -p fileforge-core docx
cargo test --locked -p fileforge-cli --test docx
```

合成包覆盖 stored/deflated、Unicode/XML 转义、段落/表格顺序、格内多段落、空白、Markdown/HTML 文字转义、不支持内容和关系、CRC、DTD、深度/文本/块数预算及无部分文档。仓库另含 python-docx 生成的简单标题、Unicode 段落和 2×2 表格样本，保留其默认样式/编号/辅助部件作为生产器烟测，生成配方见 fixture 目录 README。另含 python-docx 超链接样本；链接测试检查 Unicode 字节偏移、表格段落全局索引、内部/外部惰性目标、未解析 anchor、重复/缺失/类型错误关系、嵌套内容及关系/元数据预算。另有 python-docx 列表样本，以及编号模块的直接声明、null/0 区分、默认值/覆盖保留、缺失/重复引用、basedOn 循环/深度和条数/字符串预算测试；不构成有效标签渲染测试。样本不是复杂 Word 文件兼容性认证。CLI 测试覆盖显式格式、能力查询、JSON/非 JSON 报告、错误退出码和路径策略。

成功仅保证[存储正文子集契约](docx-extraction.md)，不证明可见文字完整、隐藏文字已剔除、列表标签已生成、Markdown 空白显示保真或完整 OOXML 有效。尚未穷举所有预算边界，平台验证仍以最终 CI 为准。

<a id="docx-合并单元格普通样本回归"></a>

### DOCX 合并单元格普通样本回归

默认拒绝合并格。`extract --format docx --include-merged-cells` 的完整正文报告单独返回有限 `gridSpan/vMerge` 锚点几何，覆盖位置为空，Markdown 不渲染跨度。DOCX → HTML 的 `convert`、`verify` 可用同一选项输出合并跨度。完整语义见[合并单元格子集](docx-extraction.md#显式合并单元格子集)和 [HTML 合同](docx-extraction.md#html-显式合并单元格子集)。

提取和 HTML 路线的测试覆盖以下场景。

- 普通未合并表在显式模式下除新增空元数据字段外与默认报告一致，默认报告省略新字段；同一正常合并表默认仍拒绝。
- 横向、纵向及组合合并的锚点跨度、空覆盖位置、存储文字与转义 Markdown。
- 非零列锚点和并行纵向合并独立结束；表后超链接与编号声明的段落索引按实际源段落计数，包含延续空段落，不按展开网格计数。
- CLI 能力声明、帮助及选项冲突在读取输入前检查。
- HTML 的横纵跨度组合与分离、续行覆盖位置省略、正文转义、同选项逐字节核对，以及非空延续格导致整份失败。

**验证状态（2026-11-06，Linux、Rust 1.99.1）：** 5 项核心合并格测试、2 项 CLI discovery 测试、7 项 CLI 定向检查通过；相关代码 rustfmt 和 core/CLI Clippy 检查通过。完整测试集、其他平台与 Office 兼容性尚未验证。此次没有运行异常/畸形 ZIP、PDF 或发布包安全审查。

复现上述核心与 CLI 普通样本测试：

```sh
cargo test --locked -p fileforge-core merged_cells_
cargo test --locked -p fileforge-cli --test docx_merged_cells_discovery
```

<a id="最小人工验收"></a>

## 六、最小人工验收

1. 使用 README 的文本样本，确认 `inspect` 为 `success`，格式为 `utf8_text`，有 `not_validated`，`outputs` 为空。
2. 在 `.txt` 文件里写入 `%PDF-1.7` 前缀，确认识别为 `pdf`，但仍声明未验证。
3. 执行 `plan --to png`，确认退出 `3`、`unsupported`、`no_conversion_engine`，输入目录无新增文件。
4. 执行 `batch` 同时包含存在与不存在的文件，确认退出 `5`，报告顺序对应参数顺序。
5. 对输入 `../outside`、输入符号链接和目录进行探测，确认拒绝，且没有访问/写入输出。
6. 检查 `--json` 输出可被 JSON 解析器完整解析，应用诊断不混入 stdout 文本。

签名前缀样本只用于测试识别，不应作为真实格式转换测试素材。[容器 smoke 示例](container-inspection.md#五可复现-smoke-测试)使用真实 ZIP 结构检查分类和拒绝，但同样不构成 Office 兼容性测试。

<a id="尚缺的验证"></a>

## 七、尚缺的验证

- 正式 JSON Schema 与消费者兼容性测试。
- 真实复杂文件语料、模糊测试、系统性竞态/挂载点/硬链接威胁测试。
- stdout 中断、不可读文件、文件并发增长/缩小和大规模资源使用测试。
- 探测路径全文 UTF-8 校验、多字节探测边界、所有 ZIP/GIF 签名变体的独立测试。
- Windows 后续提交的原生 CI 复验，以及更广的绝对路径普通/verbatim/大小写前缀变体、映射网络驱动器行为、重复拒绝后的句柄数量检查及各 Unix 变体实机验证。
- 主 CLI 超时/取消、媒体解码、其他未实现转换路线及更广输出质量测试；实验性监督器不等于主 CLI 生产隔离。

CI 为配置而非结果：应在最终提交上核验实际任务日志，不把本地 Linux 通过表述为所有平台通过。

<a id="转换与产物摘要检查"></a>

## 八、转换与产物摘要检查

```sh
cargo test --locked -p fileforge-core html
cargo test --locked -p fileforge-core xlsx_table
cargo test --locked -p fileforge-cli --test convert
cargo test --locked -p fileforge-cli --test xlsx
```

CSV/TSV → HTML 测试覆盖严格方言、转义、控制字符、输出预算及规划验证。XLSX 转换测试覆盖矩形膨胀预算、引号/类型、空区域、公式缓存及数组缺失成员、公式注入默认拒绝/显式保留、HTML 转义/NUL 拒绝、raw/JSON 输出预算与失败无部分内容。摘要测试比较精确 UTF-8 内容字节，检查 JSON 解码后摘要、raw stdout 不变、stderr 确认、空产物及内容写失败无摘要；不是来源认证或持久性证明。详见[HTML 转换](html-conversion.md)、[XLSX 转换](xlsx-table-conversion.md)和[摘要契约](architecture.md#四转换产物-sha-256)。

<a id="实验性-linux-文件输出检查"></a>

## 九、实验性 Linux 文件输出检查

```sh
FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1 cargo test -p fileforge-core --locked output:: -- --nocapture
FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1 cargo test -p fileforge-cli --locked --test file_output -- --nocapture
FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1 cargo test -p fileforge-cli --locked --test xlsx xlsx_file_outputs -- --nocapture
```

声明支持的 Linux 环境必须通过这些强制命令且无跳过；普通模式中已知平台不支持的跳过不算验收。核心检查原子不覆盖、冲突/符号链接、回调错误与 panic 清理、目录路径替换、并发发布和注入同步/链接失败。CLI 检查成对参数、内容与元数据分离、输入/硬链接冲突、非 Unicode 名称、预算/转换失败、回执输出失败不隐藏已发布结果。状态测试核对 published 与 published_not_durable 均有 publication.sha256，而未发布失败无摘要。目录同步失败不回滚或盲目重试；见[输出契约](atomic-output.md)。这些测试不模拟断电，也不证明所有 Linux 内核/文件系统支持。

<a id="原创回归语料与实验性监督器"></a>

## 十、原创回归语料与实验性监督器

```sh
cargo build --workspace --locked
python -O -m unittest discover -s tests/corpus -p 'test_*.py'
python -O tests/corpus/corpus.py --binary target/debug/fileforge --timeout 15 --report corpus-report.json
```

语料说明与生成来源见[corpus README](../tests/corpus/README.md)；[CI](../.github/workflows/ci.yml)对 Linux/macOS/Windows 运行该 harness，Windows 使用 fileforge.exe。负对照检查 harness 本身，不以 Python assert 代替验收。单机通过不等于其他平台通过。

实验性监督器另在 `experiments/extraction-supervisor` 中执行 `cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings` 和 `cargo test --locked`；可信 fixture 生命周期测试与沙箱前置条件探测不代表已将不可信输入隔离接入主 CLI，具体限制见[实验说明](../experiments/extraction-supervisor/README.md)。

<a id="windows-ntfs-输出已验证的原生-ci-范围"></a>

## 十一、Windows NTFS 输出：已验证的原生 CI 范围

Windows 输出源码测试覆盖 local-NTFS 发布/暂存链接寿命、独占共享、错误/panic 清理、冲突、junction 拒绝、UTF-16 名称、固定目录句柄、并发发布与未知状态。Windows 交叉编译不能验证这些运行时行为。[c31e4d1 / run 41779028928](https://github.com/xjfyt/FileForge/actions/runs/41779028928) 已完成且全部作业成功，包括本地 NTFS 原生核心发布测试与 CLI 测试。该结果不是断电持久性或所有 Windows/NTFS 配置的证明，后续提交仍须重新检查 CI。

确认链接的预期结果为 PublishedNotDurable（CLI 退出 1，但 published=true 且摘要保留），不是失败后自动重试。PublicationUnknown 必须保持 published/bytes_published=null、无摘要、无输出路径成功声明，并要求先核对目标。暂存有名称、delete-on-close、文件继承目录 ACL，测试不能偷换为 Linux 无名暂存或 0600 保证。详见[输出契约](atomic-output.md)。

<a id="macos-apfs-输出已验证的原生作业范围"></a>

## 十二、macOS APFS 输出：已验证的原生作业范围

新增 `atomic-output-macos` 原生作业运行 `cargo test -p fileforge-core --locked output::macos:: -- --nocapture`。源码测试包含本地 APFS/所有权挂载标志、根目录权限与扩展 ACL 拒绝、缺失/空 ACL 接受、私有暂存与错误/panic 清理、冲突不覆盖、固定根句柄、并发发布、非 UTF-8 名称及注入同步/链接结果。[4cf17fc CI](https://github.com/xjfyt/FileForge/actions/runs/41780372093) 的 APFS 专项作业与 macOS workspace/corpus 作业已通过，包括原生 CLI 测试；该提交整次 Rust CI 已完成并成功，[文档完整性运行](https://github.com/xjfyt/FileForge/actions/runs/41780372159)也成功。当前尚未提交的能力声明/测试扩展不属于这些运行的验证范围。该证据仅对应此提交和运行环境，后续提交仍需复验，交叉编译和 Linux 测试不能替代。确认发布应返回 `published_not_durable`（退出 1，完整 bytes/hash），未知结果应为 null 发布字段且无摘要、不能重试。测试不证明断电持久性、同 UID 对抗安全或所有 APFS 配置兼容性。

<a id="窄-verify-核对测试"></a>

## 十三、窄 verify 核对测试

核心测试命令：`cargo test -p fileforge-core --locked verify::`。覆盖完整相等、空内容、同长差异、短/长候选、EOF、64 KiB 边界、实际读取上限加 1 字节探测、短读/Interrupted、匹配前缀后 I/O 失败、文件增长、同文件/硬链接拒绝、已打开源不按改名后的路径重开，以及畸形源/过大候选不产生证据。CLI 专项命令 `cargo test -p fileforge-cli --locked --test verify` 检查显式路线/选表、0/6 与错误退出码区分、JSON/文本、无内容/文件写出、原生路径策略和报告预算。

这些用例只验证当前生成器的字节复现，不是通用格式、语义、视觉或 Office 兼容性验证。新 verify 修改须单独运行本地与各原生 CI，不能继承此前 APFS/NTFS 输出通过的结论。

<a id="pptx-本地文本子集检查"></a>

## 十四、PPTX 本地文本子集检查

运行 `cargo test --locked -p fileforge-core pptx` 和 `cargo test --locked -p fileforge-cli --test pptx`。检查 presentation 关系顺序（不按文件名排序）、空白/隐藏页、局部段落/矩形表格、母版/版式文字不注入、不支持的字段/对象/外部关系拒绝、预算和后页失败不返回部分结果。普通 text-run 外部 hyperlink 仅作惰性目标元数据；另检查 UTF-8 span/空标签/表格、目标不进入 text/HTML/MD、无访问或执行、混合关系和隐藏/未选页全量准入、跨页次数及复制字节预算。烟测不等于复杂幻灯片兼容性或视觉提取认证，完整语义见[PPTX 契约](pptx-extraction.md)。新提交仍须独立完成原生 CI 验证。

PPTX 图片引用专项检查内部 PNG/JPEG 声明、组/隐藏页顺序、未信任 alt/name 不进入 text、固定标记的来源歧义、错误/外部/未使用关系与扩展拒绝、元数据预算。有效小 PNG fixture 仅检查引用保留；无效图片载荷仍可返回引用的负例明确证明未进行图片验证/解码，不能作为图像兼容性通过证据。

## DOCX 选定表示输出

`cargo test --locked -p fileforge-cli --test docx` 检查 `--to text|md` raw/JSON 内容、无附加换行、精确内容摘要、限制警告、参数拒绝、解析失败不输出正文，以及文件发布/已有文件不覆盖。完整解析仍受原 DOCX 预算，不把 raw/Markdown 导出视作 Word 渲染、可见文字完整性或元数据保留认证；文件发布状态仍按各平台输出契约解释。

## PPTX 选定文本输出

`cargo test --locked -p fileforge-cli --test pptx` 覆盖显式 `--to text` raw/JSON 精确内容和 SHA-256、生成页/图片标记、限制警告、md 及错误参数预先拒绝、失败不输出部分正文与实验性不覆盖文件发布。保留隐藏/空白页不代表视觉输出；raw text 省略结构化元数据，固定标记不是源内容来源的证明。测试及原生文件发布验证须绑定最终提交。

PPTX 选择核心测试覆盖反序请求按源顺序返回、空白/隐藏页保留、原图片全局索引、非法/重复/重叠/越界及选择预算、未选页错误与完整源预算仍拒绝。`cargo test --locked -p fileforge-core pptx` 可运行这些用例；选择不是解析或隐私隔离。CLI 结果仍须在最终接口上验证。

DOCX direct `noProof` tests use an original python-docx fixture and synthetic on/off lexical/context cases. They verify unchanged stored text/link spans, strict empty-leaf validation, optional-story scope, unchanged global paragraph limits, and no partial raw/file output on late errors. They do not claim spelling checks, hidden-text resolution or Word rendering.
