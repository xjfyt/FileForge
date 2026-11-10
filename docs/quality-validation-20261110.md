# FileForge 本体质量复测：2026-11-10

本轮在 macOS 27.2 arm64 上修复解析、转换和渲染问题，并对代码、文档和独立 Demo 复核。修复前基线为 `b72a28134244b9cb1a8d51768268afa6e244079c`，历史观察见[macOS 初次验收](macos-validation-20261110.md)。本报告对应 `codex/core-quality-and-workflows` 分支本轮提交的源码。

## 修复内容

| 问题 | 当前行为 | 回归证据 |
| --- | --- | --- |
| 常规能力说明被当成警告反复打印 | 增加 `notices`，通用子集和表示范围归入说明；实际兼容损失、OCR、超链接、隐藏内容、缓存字段和导入风险继续告警 | CLI、core、MCP 回归；真实读取警告从 65 条降为 19 条 |
| HTML/Markdown/表格转换覆盖提取损失标记 | 保留提取阶段的 `lossy_partial_content` 与完整 `losses` | DOCX、PPTX、XLSX 各表示与 DOCX 图片标记模式回归 |
| DOCX/PPTX 图片导出没有遵循统一兼容策略 | 复用当前 Policy；严格模式仍拒绝越界结构，兼容模式逐项记账，图片原始字节不变 | 合成 Office fixture、真实 PPTX 内嵌图片哈希核对 |
| 兼容预处理可能剪坏 DOCX 图片子树 | 显式保留 drawing 完整子树，交给原有图片解析器校验 | 含额外 Word 段落元数据的 inline 图片导出与 HTML 回归 |
| Unix 引擎成功或非零退出后留下普通后代 | 成功、失败、超时、监控异常均执行进程组清理，报告 `unix_process_group_on_exit` | 原生单测及 macOS 合成进程 PID/PGID 实测 |
| macOS LibreOffice 默认中文方框 | 本体在没有调用方 `FONTCONFIG_FILE` 时生成系统字体配置，缓存限于本次临时目录 | 16 份真实 Office 渲染，无 Demo 字体补丁；中文页图抽查 |
| Demo 默认只导出第 1 页 | 留空默认全部页面，多页 ZIP、页图总览、逐页下载 | 真实 PPTX 10 页浏览器交互与端到端测试 |
| Demo 可能复用旧验收二进制 | 启动脚本默认增量构建当前源码，显式配置无效时直接报告原因 | 启动和无效配置回归 |
| macOS 测试临时目录使用 `/var` 别名 | 仅修正图片发布测试的临时目录，使其使用物理路径；产品仍拒绝符号链接输出路径 | 默认及全功能 workspace 测试 |

诊断字段和消费方迁移见[集成契约](integration-contract.md#诊断分类与消费方迁移)。MiWork 接入需要同时检查 `exit_code`、`fidelity`、`losses`、实际产物和发布状态。

## 自动化检查

| 检查 | 结果 |
| --- | --- |
| `cargo test --workspace --locked --no-fail-fast` | 685 通过，0 失败 |
| `cargo test --workspace --all-features --locked --no-fail-fast` | 770 通过，0 失败 |
| 默认及全功能 `cargo clippy --workspace --all-targets … -- -D warnings` | 通过 |
| `cargo fmt --all -- --check`、`git diff --check` | 通过 |
| 独立 corpus 黑盒 | 41/41 通过；绘图拒绝用例显式固定 strict，另保留 lossy 损失契约测试 |
| 本地稳健性黑盒 | 38 通过，0 失败、0 跳过 |
| Streamlit / bridge 端到端 | 10 通过，未跳过真实 PPTX 渲染 |
| Markdown 本地链接与锚点检查 | 通过 |

Streamlit AppTest 的裸线程启动可能打印 `missing ScriptRunContext`，这是测试框架上下文提示；正常运行页面无该提示。未使用全局 warning 过滤或关闭真实诊断来获得上述结果。

## 真实文件与产物

测试目录为 `/Users/xjfyt/Desktop/Data/test_data`。本轮固定二进制副本在 `target/quality-20261110/final/bin/fileforge`，SHA-256：

```text
a240c2e74aab7665af214db766862004b9bd52fc3d7e0daf73896e5393bda2a9
```

私有输入正文、完整回执、测试脚本和产物只保留在已忽略的 `target/quality-20261110/`，没有加入 Git。`final/summary.json`、`final/cases.json`、`final/inputs-before.json`、`final/inputs-after.json` 绑定最终运行；原始 138 个文件的路径、字节数与 SHA-256 前后完全相同。

- 266 次实际 CLI 调用：138 次统一读取、96 次文本/Office 内容转换、4 次 XLSX 结构读取、16 次 Office 渲染、4 次旧 Office 升级、8 次内嵌图片导出/拒绝检查。预期状态及所有已声明的哈希、文本一致性和产物检查通过。
- 读取 133 成功；3 个未知 `.xlsx` 容器、2 个临时/系统文件按契约拒绝。全部成功读取的正文与修复前基线一致。83 个 PDF 的既有文本读取行为未改变。
- 96 次内容转换成功，产物 UTF-8 哈希一致，发生兼容省略时保留损失标记。
- 16 份可读取的真实 Office 文件全部渲染成功。11 份 Word/Excel 文件导出 PDF，均可提取中文；5 份 PPT/PPTX 一次导出全部 70 页 PNG，输出页码连续、完整清单一致、所有 PNG 实际解码和尺寸/哈希检查通过。
- 另外以显式 `--pages all` 一次导出 12 页合成 PDF，12 个页图与页码、哈希一致。省略 `--pages` 同样默认全篇；选页仍保持导出 PDF 的源页序。
- 真实 PPTX 的 3 次原始内嵌图片发布成功，字节与源 ZIP 的图片一致；macOS 返回已发布但目录持久性未确认的 exit 1，按收据及实际字节核对。4 份无相应图片的文件精确返回 `invalid_picture_selection`；1 份含浮动 anchor 图片的 DOCX 仍按已声明的 inline 子集拒绝。没有将这些拒绝伪装成图片导出成功。
- 浏览器中使用新源码构建的 Demo，保持默认全部页，真实 `云栖大会介绍-重点2026.pptx` 一次生成 10 个产物并提供 ZIP 下载。字体配置来自 FileForge 本体。

LibreOffice/Poppler/Pandoc 仍使用初次验收记录中的本机已有引擎。本轮没有安装 Office 渲染软件。页图抽查确认中文正常显示，但这不代表与 PowerPoint/Word 的逐像素版式一致。

## 仍需宿主或后续实现的能力

- Unix 主动 `setsid` 分离的后代，以及 FileForge 被 `SIGKILL` 后的进程与目录回收仍需要宿主监督；本轮合成实测再次确认该边界，测试留下的进程已清理。
- OCR、未知受保护容器、PDF 表格语义、XLS 日期显示和原 Office 版式完全重建不在本轮修复范围。真实内容损失与扫描页警告保留。
- 原始内嵌图片导出仍受 DOCX inline / PPTX 图片和 PNG/JPEG 结构子集约束；它与整页渲染是两个接口。浮动图片文档可用显式 `render` 导出可视页图。
- 本轮只证明当前 macOS 环境，未代替 Windows/Linux 的原生引擎和文件系统验收。MiWork 覆盖范围仍以[能力矩阵](miwork-coverage.md)为准。

Demo 位于独立 `demo/`，Rust workspace 不依赖 Streamlit；移除 Demo 不影响 FileForge 本体。运行方式见独立 Demo 提交中的 `demo/README.md`。
