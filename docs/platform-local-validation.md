# Linux 与 macOS 本地实机验收

本指南用于在真实宿主上验证 FileForge 的读取、转换、渲染和输出边界。每次结果绑定被测提交、二进制和依赖版本。Linux 的现行外部引擎链路、Excel 精确区域和进程树专项仍待按本指南实测。macOS arm64 已于 2026-11-10 完成当前提交的本机复跑，包含字体配置和生命周期失败记录，见[macOS 实机验收记录](macos-validation-20261110.md)。

## 已有证据

| 项目 | 已执行范围 | 本轮实机待测 |
| --- | --- | --- |
| 核心与异常输入 | Windows 11 build 26300 已复跑 ZIP、CSV、ODF、PDF、路径和并发读。按构建记录项目数与峰值 | Linux 与 macOS 各运行一次当前提交的同组用例 |
| Word、PPT、Excel 与 PDF | Windows 已用明确版本的 WordCraft、DeckCraft、LibreOffice、Poppler 核对代表文件、选页、PNG/JPG 和真实 Excel 整工作簿打印。Pandoc 重排也有 Windows 证据 | Linux 与 macOS 的实际安装路径、字体、页数和视觉质量 |
| 单文件发布 | Linux 和 Windows 有各自专项设计和历史证据。macOS 本地 APFS 有既往原生 CI 记录 | 用当前二进制和本次文件系统复跑，记录退出码和发布状态 |
| 生命周期与隔离 | Windows 已用真实 Win32 Job 和 Rust 合成引擎复测普通后代。Linux 的命名空间、资源控制和监督器各有独立合成实验 | Linux/macOS 当前产品的实机回收、网络与文件系统约束，Windows 的多层后代、宿主退出和嵌套 Job |

本机证据随提交和环境变化。 [异常输入和资源](local-robustness.md) · [Office 后端实测](decisions/ADR-0003-pptx-rendering.md) · [MiWork 对照](miwork-coverage.md) · [原子输出](atomic-output.md)

2026-11-10 macOS 增量：默认 / 全特性分别 677 / 762 项测试通过（全特性使用物理 TMPDIR）；异常输入 38 项通过；83 份真实 PDF 共 190 页与 PDFium 页数一致；16 份标准 Office 容器完成 LibreOffice PDF 输出，4 份真实 XLSX 选区与合成跨表公式通过。默认字体环境出现中文缺字，显式 Fontconfig 后复测恢复。Unix 超时能清理普通组内后代，但成功退出、非零退出、分离后代及 FileForge 被强制退出仍有残留。上表保留跨平台清单，各 macOS 项的本轮状态以[详细记录](macos-validation-20261110.md)为准。

## 准备原生构建与工具

在仓库根目录执行。每个平台和 feature 使用独立 target 目录，避免测试期间被另一构建替换。以下示例为默认 CLI。MCP 或图片处理 feature 若用于交付，另对实际组合复测。

```sh
umask 077
RUN="$(mktemp -d "${TMPDIR:-/tmp}/fileforge-native.XXXXXX")"
RUN="$(cd "$RUN" && pwd -P)"
INPUT="$RUN/input"
OUT="$RUN/out"
mkdir "$INPUT" "$OUT"
TARGET="$RUN/target-default"

git rev-parse HEAD > "$RUN/commit.txt"
git status --porcelain=v1 > "$RUN/worktree.txt"
uname -a > "$RUN/os.txt"
rustc -vV > "$RUN/rust.txt"
python3 --version > "$RUN/python.txt"
cargo test --workspace --locked --target-dir "$TARGET"
cargo build --locked -p fileforge-cli --target-dir "$TARGET"
FF="$TARGET/debug/fileforge"
"$FF" --json capabilities > "$RUN/capabilities.json"
"$FF" render --help > "$RUN/render-help.txt"
"$FF" reformat --help > "$RUN/reformat-help.txt"
if command -v shasum >/dev/null 2>&1; then
  shasum -a 256 "$FF"
else
  sha256sum "$FF"
fi > "$RUN/fileforge.sha256"
```

macOS 另保存 `sw_vers`、`uname -m`、`file "$FF"`、`df -P "$RUN"`。Linux 保存 `uname -m`、`ldd --version`、`file "$FF"`、`df -T "$RUN"`。已有依赖缓存时可加 `--offline`。如果系统临时目录禁止执行，在允许执行的受控目录创建验收目录。发布兼容性须复测最终交付二进制，并记录原生架构及最低系统或 glibc。 [六目标构建](six-target-build.md)

| 功能 | 配置的绝对路径 | 实机核对 |
| --- | --- | --- |
| PDF 计数和栅格化 | `--poppler-bin` 为同时包含 `pdfinfo` 与 `pdftoppm` 的目录。用 `command -v pdfinfo` 定位安装前缀 | 分别执行 `pdfinfo -v`、`pdftoppm -v`，确认同一套工具，PNG 与 JPG 都能输出 |
| LibreOffice | `--office-exe` 或 `--engine-exe`。Linux 通常由 `command -v soffice` 定位。macOS 图形安装的常见入口为 `/Applications/LibreOffice.app/Contents/MacOS/soffice` | 核对 `--version`、应用启动权限、执行架构和独立临时 profile |
| WordCraft、DeckCraft | `--office-exe` 指向实际的 `wordcraft-cli` 或 `deckcraft-cli` | 保存版本与命令帮助。`--wordcraft-strict` 要求引擎支持严格导出。缺依赖或版本不匹配时标待测 |
| Pandoc | `reformat --engine-exe` 指向实际 Pandoc | 保存 `--version`，用真实的 sandbox DOCX 转换确认安装携带所需模板数据 |
| 独立质检 | Poppler 同目录中的 `pdftotext` 和图像查看器。自动画质检查的依赖按实验说明准备 | 保存参考引擎和实际字体，使用能逐页核对的中英混排样本 |

GUI 可打开与 CLI 可用分别验证。若系统签名、权限或沙箱拒绝启动，保留错误和实际路径。仅将可信测试文件交给 `--trusted-input`，本机保留样本与回执。

## 本地解析和发布

```sh
python3 -BO scripts/check_local_robustness.py --binary "$FF" --report "$RUN/robustness.json"
python3 -BO tests/corpus/corpus.py --binary "$FF" --report "$RUN/corpus.json"
```

通过条件为脚本退出 0，预期拒绝、部分 PDF 退出码、路径边界和并发读取一致。跳过项保留原因，系统不允许创建符号链接时另行验证相应路径边界。代表性用户样本单独记录输入 SHA-256、命令、报告和实际内容判据。

单文件发布使用已有、所有者可控制的目录。Linux 使用本地 ext-family、XFS、Btrfs 或 tmpfs。macOS 使用启用所有权的本地 APFS，目录避免符号链接父链、组/其他用户可写位和额外 ACL。使用物理目录路径，`pwd -P` 可消除 macOS 中 `/var` 等路径别名。

```sh
printf 'item,count\nalpha,2\n' > "$INPUT/items.csv"
mkdir "$RUN/publish"
"$FF" --root "$INPUT" --json convert items.csv --format csv --to html \
  --output-root "$RUN/publish" --output items.html
```

核对 `publication.sha256` 与文件字节，再重复同一请求确认已有文件不被覆盖。macOS 已确认发布可能以退出 1 和 `output_published_not_durable` 表示目录持久性未确认，需与真正的写入失败分别记录。并行同名发布、目标符号链接和不受支持的文件系统另做负例。 [原子输出测试](atomic-output.md) · [Linux 输出检查](testing.md#实验性-linux-文件输出检查)

在支持的文件系统上复跑专项测试，将相同物理目录作为临时目录：

```sh
TMPDIR="$RUN" FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1 \
  cargo test --locked -p fileforge-core --target-dir "$TARGET" output:: -- --nocapture
TMPDIR="$RUN" FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1 \
  cargo test --locked -p fileforge-cli --target-dir "$TARGET" --test file_output -- --nocapture
```

## Word、PPT 和 PDF 渲染

准备含 CJK、表格和嵌图的 DOCX、4:3 PPTX、含隐藏页的 16:9 PPTX，以及恰好 12 页且每页有唯一标签的 PDF。可在 Writer 中插入 11 个分页符并逐页写入 `PAGE_01` 至 `PAGE_12`，用独立 `pdfinfo`、`pdftotext` 核实参考页数与标签。样本放在 `$INPUT`。 [仓库 PPTX 合成样本与画质检查](../experiments/pptx-render-fidelity/README.md)

### PDF 文本层选页

```sh
"$FF" --root "$INPUT" --json extract paged.pdf --format pdf \
  --pages 5,1-2 > "$RUN/pdf-text-selected.json"
"$FF" --root "$INPUT" --json document paged.pdf --pages 5,1-2 \
  --no-sections > "$RUN/pdf-document-selected.json"
```

显式读取报告的 `document.page_count` 与统一报告的 `pages` 都应为 12，`pages_selected` 都应为 `[1,2,5]`。正文只出现对应标签，按源页序。统一报告的 `--no-sections` 保留正文，`sections` 为空数组。子集未覆盖整份文档时 `pdf_type` 应为 `undetermined`。重叠、重复和越界选择须拒绝。部分读取另用 `--allow-partial-pdf-pages` 对照含坏页的合成文件，检查退出 5、`pages_undecodable` 和 `pages_needing_ocr` 分开记录，损坏页树仍整体失败。

Windows 本地对照了 83 份真实 PDF，共 190 页。83 份默认读取结果与上一版一致。对各文件选取首尾页，共 138 个选中页，其文本、原始页号及无文字页标记与同一文件的整篇结果一致。

### 渲染与重排

将 `POPPLER`、`SOFFICE`、`WORDCRAFT`、`DECKCRAFT`、`PANDOC` 指向已确认的绝对工具路径。每条命令保留回执。

```sh
"$FF" --root "$INPUT" --json render paged.pdf --backend poppler \
  --poppler-bin "$POPPLER" --output-dir "$OUT" --trusted-input \
  --to png --pages 12,1-10 --max-side 1600 > "$RUN/pdf-selected.json"
"$FF" --root "$INPUT" --json render review.docx --backend libreoffice \
  --office-exe "$SOFFICE" --poppler-bin "$POPPLER" --output-dir "$OUT" \
  --trusted-input --to pdf > "$RUN/word-pdf.json"
"$FF" --root "$INPUT" --json render review.docx --backend wordcraft \
  --office-exe "$WORDCRAFT" --poppler-bin "$POPPLER" --output-dir "$OUT" \
  --trusted-input --wordcraft-strict --pages 1 > "$RUN/wordcraft-png.json"
"$FF" --root "$INPUT" --json render review.pptx --backend deckcraft \
  --office-exe "$DECKCRAFT" --poppler-bin "$POPPLER" --output-dir "$OUT" \
  --trusted-input --to jpg > "$RUN/deck-jpg.json"
"$FF" --root "$INPUT" --json reformat review.docx --backend pandoc \
  --engine-exe "$PANDOC" --from docx --to html --output-dir "$OUT" \
  --trusted-input > "$RUN/reformat-html.json"
```

- **页码与产物**。对 `12,1-10` 检查 `page_count=12`，`outputs[].source_page` 为 1 至 10 和 12，顺序为导出 PDF 页序，第 11 页无产物。用 `--pages 3-2`、`1,1`、`0`、`13` 验证拒绝，失败时没有完成清单或部分产物。另测试 JPG、`--max-side 4096`、带空格与 `#%` 的输入和临时目录，以及共用输出父目录的并行作业。
- **内容与质量**。核对本次 `manifest.json`、每项路径、SHA-256、字节数和尺寸，独立打开图像。逐页查看中文、字体替代、纵横比、裁切、表格和隐藏页。Word 页数取决于排版引擎与字体。DeckCraft 可能省略隐藏幻灯片，按导出 PDF 页号核对并记录与源序号的差异。
- **可编辑格式**。检查 Pandoc 产物的 UTF-8 和关键段落，旧 Office 升级产物则用独立 ZIP 和主部件解析验证，再检查编辑器能否打开。PDF 到 DOCX 的纯文本层路线单独记录 `fidelity`。 [转换与回执契约](integration-contract.md#二页图与-pdf-渲染)

可用标准库核对选页回执和产物摘要：

```sh
python3 -I - "$RUN/pdf-selected.json" <<'PY'
import hashlib
import json
from pathlib import Path
import sys

report = json.loads(Path(sys.argv[1]).read_bytes())
assert report["status"] == "success" and report["page_count"] == 12
assert report["page_numbering"] == "one_based_exported_pdf"
job = Path(report["output_dir"]).resolve()
assert json.loads((job / "manifest.json").read_bytes()) == report
assert [item["source_page"] for item in report["outputs"]] == [*range(1, 11), 12]
for item in report["outputs"]:
    path = Path(item["path"]).resolve()
    assert path.parent == job
    payload = path.read_bytes()
    assert len(payload) == item["size_bytes"]
    assert hashlib.sha256(payload).hexdigest() == item["sha256"]
    assert max(item["width"], item["height"]) <= 1600
PY
```

## Excel 工作表与精确 A1 区域

准备两张可见表和一张隐藏表的 XLSX，目标表名为 `费用 甲`。在 `B2:D8` 写入 `IN_RANGE`，区域外的 `A1`、`E9` 和其他表分别写入不同标记。另保存含已有打印区、手工分页、横向纸张、合并格及跨表公式的副本。保留源文件 SHA-256。

先执行整工作簿的 `render --backend libreoffice --to pdf`，记录打印页和实际 Calc 设置。对支持 `xlsx_print_selection` 的二进制，再执行：

```sh
"$FF" --root "$INPUT" --json render finance.xlsx --backend libreoffice \
  --office-exe "$SOFFICE" --poppler-bin "$POPPLER" --output-dir "$OUT" \
  --trusted-input --to pdf --sheet '费用 甲' --range B2:D8 > "$RUN/excel-range.json"
```

`--sheet` 需要精确、可见的普通工作表。仅选表时沿用该表已有打印区，指定 `--range` 则覆盖私有副本的打印区。A1 范围最多 100 万格，且仅供 LibreOffice XLSX 路线使用。核对成功回执的 `xlsx_print_selection.sheet`、`range`、打印页数以及输入哈希。源文件保持不变，其他工作表及区域外数据仍可参与 Calc 求值。打印页也可能包含页眉、页脚或与范围相交的绘图对象。

通过要求为独立 PDF 查看器和文字提取都能找到 `IN_RANGE`，并核对区域边缘、页数、其他标记的排除情况和原工作簿未修改。不存在的工作表、无效或逆序范围、部分相交的合并格、隐藏表及跨表公式须分别记录拒绝或输出语义。打印页号与工作表行列坐标分别记录。

Windows 已实测中文、`&` 和撇号组成的非首表表名。合成用例生成 PDF、PNG 和 JPG。PDF 文本核对排除了其他可见表、隐藏表、区域外单元格和重复打印标题，跨表公式结果保留为 47。页图核对了蓝色填充和横向纸张。隐藏表、不存在的表、越界范围和超过一百万格均拒绝且无产物。

四份真实 XLSX 的首张可见工作表以 `A1:D8` 选区渲染，分别输出 1、6、6、1 张 PNG，均通过独立图像解码。上述合成和真实用例的源文件 SHA-256 均未改变。Linux 和 macOS 的同等对照仍待实机。

## 资源、权限和进程树

- 对常规任务记录输入大小、墙钟、峰值工作集、临时磁盘最大占用、输出页数和产物字节，重复相同任务数次。Linux 若安装 GNU time，可用 `/usr/bin/time -v`。macOS 用 `/usr/bin/time -l`，保留原始单位与报告。若另采样 `ps` 的 RSS 和进程组，注明采样间隔与共享页可能重复计数。父进程与外部引擎的数据分开记录。
- Unix 的 `process_lifetime` 为 `unix_process_group_on_exit`。成功、非零退出和超时后均应清理组内后代。对 `setsid`、FileForge 被强制退出及持有继承描述符的后代分别记录观察；分离进程组及父进程强制终止仍需宿主监督。
- Windows 的 `process_lifetime` 为 `windows_job_object` 时，任务子进程在恢复执行前进入独立 Job，结束时等待 Job 中的活动进程归零。验证普通后代、多层后代、成功和非零退出、父进程异常退出、Job 嵌套或分配失败、超时及多个任务互不影响。记录 PID 和创建时间，确认既存 WPS、LibreOffice 或 Office 进程不受影响。Job 无法建立时应返回启动失败，无法确认活动进程归零时应返回 `render_process_cleanup_failed`，均无成功产物。该字段只描述进程生命周期策略。
- 工作目录和独立 LibreOffice profile 用于任务隔开。OS 文件访问、网络、IPC 和资源隔离需要单独机制与负例。Linux 的 cgroup v2 委派、命名空间、挂载与 seccomp 只在已获准环境中验证，保留失败记录。macOS 如采用宿主隔离 runner 或专用 VM，分别记录实际配置和拒绝日志。没有 OS 隔离证据的外部引擎仅用于可信输入。 [隔离 ADR](decisions/ADR-0002-extraction-containment.md) · [Linux 诊断](../experiments/linux-sandbox/README.md) · [资源实验](../experiments/linux-resource-controls/README.md) · [监督器实验](../experiments/extraction-supervisor/README.md)

每个组合记录「通过」「失败」或「待实机」，至少留存 OS/架构、二进制 SHA-256、依赖路径与版本、命令、输入和产物摘要、退出码、JSON 回执、独立质量核对和资源测量。构建成功、退出码为 0 或图片可打开，各自只覆盖对应的单项证据。

### Unix 超时的最小合成负例

用前述可信 PPTX 作为输入，替身只启动一个计时进程。将日志保存在验收目录，预期 CLI 退出 1。

```sh
cat > "$RUN/engine-timeout" <<'SH'
#!/bin/sh
sleep 30 &
ps -o pid=,ppid=,pgid=,lstart=,stat=,args= -p "$$,$!" > "$FILEFORGE_TEST_PROCESSES"
wait
SH
chmod 700 "$RUN/engine-timeout"
mkdir "$RUN/timeout-tmp" "$RUN/timeout-out"
status=0
TMPDIR="$RUN/timeout-tmp" FILEFORGE_TEST_PROCESSES="$RUN/processes.txt" \
  "$FF" --root "$INPUT" --json render review.pptx --backend deckcraft \
  --office-exe "$RUN/engine-timeout" --poppler-bin "$POPPLER" \
  --output-dir "$RUN/timeout-out" --trusted-input --timeout-secs 2 \
  > "$RUN/timeout.json" || status=$?
test "$status" -eq 1
test -z "$(ls -A "$RUN/timeout-tmp")"
test -z "$(ls -A "$RUN/timeout-out")"
```

用进程记录中的 PID、PGID 和创建时间查询 `ps`，避免把 PID 重用认作残留。此例通过要求为 `render_timeout`、本次无完成清单，以及组内没有仍运行的测试替身或后代。若 `processes.txt` 未写出，重跑或标记取证不足。使用不同的替身变体验证提前退出和分离进程组，分别记录结果。

### Windows 已执行的 Job 回收用例

```powershell
cargo test --locked -p fileforge-cli --bin fileforge windows_job::tests::stops_descendants_after_success_failure_and_timeout
```

Rust 合成引擎在真实 Win32 Job 内派生普通子进程。已验证引擎成功退出、引擎返回 7 和 4 秒超时三种情况下，观察到的普通子进程都退出。多层后代、外层 Job 拒绝、FileForge 父进程异常退出、既存 Office 进程共存以及系统资源上限仍待专项验证。 [测试源码](../crates/fileforge-cli/src/windows_job.rs)
