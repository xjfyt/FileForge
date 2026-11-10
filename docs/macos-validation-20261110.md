# macOS 实机验收记录：2026-11-10

这是修复前源码的历史基线；后续本体修复与当前验证结果见[质量复测记录](quality-validation-20261110.md)。

本轮按[跨平台本地验收指南](platform-local-validation.md)补测当前 Mac。读取、显式转换、Excel 选区和普通进程组超时回收已有本机证据；中文渲染需要显式字体配置，Unix 进程生命周期仍有缺口。未修改产品实现或已有测试断言，不能宣布原始里程碑整体完成。

## 一、环境、输入与证据位置

| 项目 | 本次环境 |
| --- | --- |
| 源码 | `b72a28134244b9cb1a8d51768268afa6e244079c`，开始时工作区干净 |
| 系统 | macOS 27.2，build 26B123，Darwin 27.2.0，arm64 |
| 工具链 | rustc 1.97.1，Cargo 1.97.1 |
| 文件系统 | 本机 APFS，Owners Enabled；输出目录权限 0700 |
| 原始输入 | `/Users/xjfyt/Desktop/Data/test_data`，递归 138 个文件 |
| LibreOffice | Codex 本地运行时的 LibreOfficeDev 26.8.0.0.alpha0，提交 `2c87e51eeaa2b413ff4ae097b2705eea1995d8e5` |
| Poppler | 同一本地运行时的 `pdfinfo` / `pdftoppm` 26.05.0 |
| Pandoc | `/usr/local/bin/pandoc`，3.8.1 |
| 独立检查 | PDFium、Pillow、openpyxl、Python 标准库 ZIP/XML |

未安装或改写系统软件。WordCraft、DeckCraft 未找到，未把同名合成替身当作真实引擎验收。

本地原始记录在 `target/local-validation/macos-20261110/`。最终真实语料复核在其 `confirmed/` 子目录，含固定二进制副本、逐次 CLI 参数与 JSON、输入前后清单、产物、字体配置和测试脚本。这些文件含用户正文，只保留在已忽略的 `target/`，没有加入版本控制。

最终复核固定使用以下副本，全部调用完成后再次核对 SHA-256，未变化：

| 二进制 | SHA-256 |
| --- | --- |
| `confirmed/bin/fileforge-default` | `caea3d0651d423c8180c559c96b31a33d7c4d7b88ca1e2a56da8c902682633b3` |
| `confirmed/bin/fileforge-all` | `dfa2cd6110bade83fb9e36ddd1f7f1d09334167109e3a7de20a7c744b390e645` |

先前 Cargo 专项重建曾替换默认构建路径，所以最终将二进制复制冻结，再重跑真实语料矩阵。初轮 workspace 测试及初轮 corpus 的构建身份保留在原始日志；最终真实语料以 `confirmed/summary.json` 绑定的副本为准。

## 二、自动化回归

| 检查 | 结果 | 本地证据 |
| --- | --- | --- |
| `cargo fmt --all --check` | 通过 | `logs/fmt.log` |
| 默认 / 全特性 clippy，`-D warnings` | 均通过 | `logs/clippy.log`、`logs/clippy-all.log` |
| 默认 workspace tests | 677 通过，0 失败 | `logs/cargo-test-default.log` |
| 全特性，默认系统临时目录 | 提前停止：2 项图片发布失败 | `logs/cargo-test-all.log` |
| 全特性，物理 TMPDIR，强制原子输出 | 762 通过，0 失败 | `logs/cargo-test-all-physical-tmp.log` |
| 强制 APFS 核心 / CLI 发布专项 | 12 / 8 项通过 | `logs/atomic-core.log`、`logs/atomic-cli.log` |
| 异常输入、预算、路径、并发 | 38 通过，0 失败、0 跳过 | `confirmed/robustness.json` |
| 原始 corpus，默认 lossy | 40/41，通过率不应写成全绿 | `confirmed/corpus.json` |
| 同一 corpus 显式 strict 对照 | 41/41 | `confirmed/corpus-strict.json` |

两项全特性初轮失败为 `target_jpeg_success_unreachable_and_no_replace`、`target_native_webp_zero_quality_and_alpha`。系统 TMPDIR 使用 `/var/folders/...`，其父链包含 `/var` 符号链接。图片已完成编码，但发布返回 `output_io_error`、`not_published`；不能把它解释成允许的 `published_not_durable`。使用仓库下 0700 的物理路径 TMPDIR 后，完整测试全部通过。此次没有放宽产品输出路径检查；默认临时目录下的测试可移植性问题仍存在。

corpus 唯一失败是 `docx_drawing_unsupported`：夹具为含正文和空 `<w:drawing/>` 的 DOCX，旧预期为退出 3。当前默认 lossy 返回 0，记录图形省略损失；strict 返回 3 且无部分正文。附加 strict 对照通过，不能抵消原始默认模式脚本的失败。后续应把夹具策略显式化，并分别保留 lossy 损失和 strict 拒绝断言。

## 三、真实语料与产物检查

主矩阵 625 次 CLI 调用；补充字体、选页和图片导出 36 次。预期拒绝与成功发布但未确认持久性的退出码单独判断，没有将所有非零退出认作产品失败。

| 范围 | 结果与判据 |
| --- | --- |
| 全目录探测 / batch | 138 个输入，batch 136 个有序报告、2 个临时文件跳过；单项 SHA-256 与源字节对照 |
| 统一读取 | 137 次 `document`：133 成功，3 个未知容器拒绝，1 个 Office 锁文件排除；另一个 `desktop.ini` 在探测 / batch 中排除 |
| 成功读取构成 | PDF 83、Markdown/UTF-8 34、DOCX 4、PPTX 4、XLSX 4、DOC 2、PPT 1、XLS 1 |
| PDF | 83 份、190 页；独立 PDFium 页数全部一致，81 份 text_based、2 份 scanned |
| PDF 首尾选页 | 83 份分别核对 `extract --pages` 与 `document --pages --no-sections`，共 166 个选页报告；源页号、正文、排序、总页数一致 |
| PDF 部分模式 | 83 份开启 `--allow-partial-pdf-pages` 后与默认正文 / 章节一致；损坏页负例由异常输入专项覆盖 |
| PDF 独立文本观察 | 去掉非字母数字后，按字符多重集计算相对 PDFium 的覆盖率，有文字样本最低 99.56%；此指标不验证顺序或版面 |
| Markdown | 34 份与 UTF-8 源文本逐字符相同，允许移除首 BOM |
| DOCX / PPTX | 8 份正文与独立 XML 字符多重集对照覆盖率均 100%；PPTX 沿 presentation 关系取放映部件，排除孤立 slide XML。此指标不证明顺序或可见版式 |
| Office → PDF | 标准容器 16 份均成功：DOC 2、DOCX 4、PPT 1、PPTX 4、XLS 1、XLSX 4 |
| 旧 Office 升级 | 2 个 DOC → DOCX、PPT → PPTX、XLS → XLSX；ZIP CRC 与主部件存在检查通过 |
| Pandoc | 4 个 DOCX 各转 Markdown / TXT / HTML，共 12 条；2 个 Markdown 各转 DOCX / HTML，共 4 条，均成功 |
| XLSX 结构转换 | 4 份首表 `A1:D8` → CSV / TSV / HTML / Markdown，16 条均成功 |
| XLSX 真实选区渲染 | 4 份首个可见表 `A1:D8` 分别生成 1、6、6、1 页 PNG；显式字体配置后结果仍相同 |
| 真实图片导出 | 8 份 DOCX/PPTX 尝试导出首图，6 次子集不支持、2 次 PNG 预算拒绝；没有真实图片导出成功证据 |

3 个未知容器就是[既有缺口 10](known-gaps.md#10-三份-xlsx-样本使用未知容器)，本机再次得到 `unsupported_document` / `unsupported_render_format`。没有把扩展名当作标准 XLSX，也没有将其保护状态猜为已知加密格式。

主矩阵的 64 个成功渲染 / 重排任务逐项核对清单、产物字节数、SHA-256；图像用 Pillow 完整解码并核对尺寸，PDF 用 PDFium 核对页数，OOXML 用 ZIP 核对。完成产物保存在每任务独立目录。

## 四、Excel、PDF 与 APFS 专项

合成 XLSX 使用非首表 `费用 甲&'乙`、隐藏表、重复打印标题、区域外标记、单元格填色、横向纸张及跨表公式。`B2:D8` 分别输出 PDF / PNG / JPG。独立 PDF 文本中存在 `IN_RANGE` 和公式结果 `47`，没有其他表、隐藏表、`A1`、`E9` 的标记。隐藏表、不存在表、逆序范围和超过一百万格均拒绝且没有新产物。

合成 12 页 PDF 逐页写入唯一标签。PNG / JPG 的 `--pages 12,1-10` 均只输出源序 1–10、12，图片完整解码；`extract --pages 5,1-2` 仅含第 1、2、5 页标签，类型为 `undetermined`。单页 `--max-side 4096` 输出最长边恰为 4096。真实 PDF 的 0、重复、逆序、越界选择均拒绝。

APFS 单文件发布返回退出 1、`published_not_durable`、`published=true`，文件哈希与回执一致。已有目标和目标符号链接返回 `output_exists`，原字节未变化。两个同名并发请求仅一个发布，另一个冲突；两者退出均为 1，必须读回执区分结果。 [输出契约](atomic-output.md)

输入树测试前后共 138 个文件的路径、大小、SHA-256 完全一致，证据为 `confirmed/inputs-before.json` 与 `confirmed/inputs-after.json`。

## 五、中文渲染的环境问题与复测

默认运行时 LibreOffice 返回成功，但抽查的 Word / PPT 页图出现中文方框或缺字，不能判视觉通过。仅在验收目录新建 Fontconfig 配置，再给 FileForge 及其后代传入 `FONTCONFIG_FILE` 后，Word、PPT 与 Excel 抽查恢复中文。未修改 LibreOffice 包或系统字体：

```xml
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <dir>/System/Library/Fonts</dir>
  <dir>/System/Library/AssetsV2/com_apple_MobileAsset_Font8</dir>
  <dir>/Library/Fonts</dir>
  <cachedir>/ABSOLUTE/VALIDATION/DIRECTORY/font-cache</cachedir>
</fontconfig>
```

配置属于本机 macOS 27.2 的实测方案，`cachedir` 要改成实际验收目录；其他系统的字体资产目录需另行检查。调用时设置 `FONTCONFIG_FILE=/absolute/path/fonts.conf`。复测了全部 16 份 Office PDF、4 个真实 Excel 选区及 PPT / PPTX 代表 PNG/JPG，清单、哈希、图像解码均通过，所有 Office PDF 都含中文文字。Word、PPT、Excel 各抽查页图确认实际字形显示。

字体会显著改变分页，例如公司介绍 DOCX 从缺字环境的 7 页变为 13 页，采购 XLSX 从 19 页变为 28 页。不能把缺字环境页数当作参考值；恢复字形也没有证明与 Office/WPS 原字体及版式一致。现有 `backend_rendered_unverified_against_source` 声明仍准确。

## 六、Unix 进程生命周期实测缺口

使用本地 Python 合成 DeckCraft 命令接口替身、真实 PPTX 输入和已有 PDF 载荷。替身只派生本轮计时进程，逐项记录 PID、PGID 和 `ps` 状态，不是 DeckCraft 引擎兼容性测试。

| 场景 | FileForge 结果 | 进程 / 临时目录观察 |
| --- | --- | --- |
| 引擎等待普通后代，2 秒超时 | `render_timeout`，退出 1 | 同组引擎和后代均消失，临时目录清理，无产物 |
| 引擎成功退出，遗留普通后代 | 退出 0，有完成 PDF | 后代仍运行且被 launchd 接管 |
| 引擎退出 7，遗留普通后代 | `render_process_failed`，退出 1 | 后代仍运行，无完成产物 |
| 后代 `setsid` 分离后超时 | `render_timeout`，退出 1 | 引擎退出，分离后代仍运行 |
| 强制 SIGKILL FileForge | 进程退出 -9，无回执 | 引擎和后代仍运行，遗留本任务 scratch 目录 |

每次观测后均按记录 PID 清理本轮替身及后代；没有结束其他应用。强制结束场景的 scratch 留在验收目录作为取证。该结果确认 `unix_process_group_on_timeout` 只覆盖超时时仍在组内的进程。建议单列正常 / 非零退出的进程组收尾，并明确父进程死亡与脱离进程组所需的宿主监督边界。 [生命周期实现](../crates/fileforge-cli/src/render.rs)

## 七、尚未验收的范围

真实 WordCraft / DeckCraft、Linux 和 Windows、本机之外架构、macOS 12 最低系统、WPS/Office 逐页视觉金标、字体完全等价、磁盘满/断电恢复、网络/文件系统隔离和硬资源上限仍未覆盖。没有增加 OCR、音视频或任意格式转换的实现声明。资源只保留了代表 PDF 读取的 macOS `time -l` 原始观测（最大 RSS 12,845,056 字节），不作为完整引擎进程树峰值或性能承诺。

后续优先处理 Unix 正常 / 失败退出的后代清理、默认临时目录下的图片测试可移植性、corpus 的兼容策略预期；部署中文渲染时固定并验证字体配置，再建立逐页视觉参考。
