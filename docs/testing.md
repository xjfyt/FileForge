# 测试与验收指南

## 标准检查

在仓库根目录执行：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

不要用 `cargo fmt` 自动改写来代替格式检查结果。依赖首次获取可能需要网络；`--locked` 保证不隐式改写锁文件，不能保证依赖已缓存。

## 当前自动化覆盖

核心测试包括：主要前缀签名、空/未知输入、路径遍历拒绝、扩展名与内容不一致、输入大小预算、无转换规划、符号链接/目录拒绝、批量边界与顺序及部分失败、根目录描述符在路径替换后保持原对象、8192 字节读取预算、根外绝对路径拒绝、FIFO 不阻塞拒绝。

ZIP/OOXML 核心测试包括：普通/空 ZIP、三个家族标记、扩展名误导、缺标记、重复/歧义条目、目录与本地头名称/大小不一致、标准 12/16 字节 descriptor（含 CRC 恰等于签名）、乱序目录和流式 ZIP 写入器、descriptor 字段/长度/间隙/重叠拒绝、加密/ZIP64/分卷拒绝、声明量与目录/条目预算、危险路径、截断和最大注释长度。这些测试不证明载荷内容有效。

CLI 集成测试包括：帮助/版本、真实能力列表、参数错误 JSON 与退出码、单文件报告字段、plan 不写文件、安全拒绝及部分失败批量。部分测试按平台条件编译。Windows 已增加专用安全路径测试，但原生执行和最终 CI 结果仍待确认；不能以 Linux 通过或交叉编译成功替代 Windows 验收。

Windows 源码测试覆盖：ADS/设备名/模糊路径与 UNC 拒绝、junction 与根目录祖先 junction 拒绝、中间目录被替换为 junction 后仍读取已打开对象、根目录路径替换、非 Unicode UTF-16 文件名。junction 测试必须执行；普通符号链接测试仅在缺少相应 Windows 权限（1314）时跳过，并打印说明。

测试源文件：

- `crates/fileforge-core/src/lib.rs` 中的 `tests` 模块
- `crates/fileforge-cli/tests/cli.rs`
- `crates/fileforge-core/src/windows.rs` 中的 Windows 专用测试
- `crates/fileforge-core/src/container.rs` 中的容器测试

## 表格提取检查

CSV/TSV 核心与 CLI 测试位于 `crates/fileforge-core/src/delimited.rs` 和 `crates/fileforge-cli/tests/extract.rs`。XLSX 核心与 CLI 测试位于 `crates/fileforge-core/src/xlsx.rs` 和 `crates/fileforge-cli/tests/xlsx.rs`。

```sh
cargo test --locked -p fileforge-core xlsx
cargo test --locked -p fileforge-cli --test xlsx
```

XLSX 合成包测试覆盖 stored/deflated、共享/内联文本和转义、命名空间前缀、稀疏坐标、公式缓存缺失/空字符串、共享跟随格先于锚点、跨表独立共享组、稀疏数组成员、缺失/重复共享锚点与范围冲突、公式组预算、合并范围 1024/1025 边界与重叠/反向/越界拒绝、合并区域不物化且保留从属值、数字格式声明/继承标志保留与样式索引/自定义 ID/计数预算检查、非法关系和坐标、CRC/长度、压缩流结束与尾随字节、XML/输入/解压与文本扩张预算。CLI 检查能力列表、JSON/文本输出、失败退出码、无部分工作簿、路径拒绝和输入不变。具体语义与预算见[XLSX 契约](xlsx-extraction.md)。这些测试不是完整 OOXML 验证、真实 Excel 文件兼容性认证或所有预算边界的穷举；Windows 仍需原生执行。

## 最小人工验收

1. 使用 README 的文本样本，确认 `inspect` 为 `success`，格式为 `utf8_text`，有 `not_validated`，`outputs` 为空。
2. 在 `.txt` 文件里写入 `%PDF-1.7` 前缀，确认识别为 `pdf`，但仍声明未验证。
3. 执行 `plan --to png`，确认退出 `3`、`unsupported`、`no_conversion_engine`，输入目录无新增文件。
4. 执行 `batch` 同时包含存在与不存在的文件，确认退出 `5`，报告顺序对应参数顺序。
5. 对输入 `../outside`、输入符号链接和目录进行探测，确认拒绝，且没有访问/写入输出。
6. 检查 `--json` 输出可被 JSON 解析器完整解析，应用诊断不混入 stdout 文本。

签名前缀样本只用于测试识别，不应作为真实格式转换测试素材。[容器 smoke 示例](container-inspection.md#可复现-smoke-测试)使用真实 ZIP 结构检查分类和拒绝，但同样不构成 Office 兼容性测试。

## 尚缺的验证

- 正式 JSON Schema 与消费者兼容性测试。
- 真实复杂文件语料、模糊测试、系统性竞态/挂载点/硬链接威胁测试。
- stdout 中断、不可读文件、文件并发增长/缩小和大规模资源使用测试。
- 探测路径全文 UTF-8 校验、多字节探测边界、所有 ZIP/GIF 签名变体的独立测试。
- Windows 最终原生 CI 验收、绝对路径普通/verbatim/大小写前缀变体、映射网络驱动器行为、重复拒绝后的句柄数量检查及各 Unix 变体实机验证。
- 超时/取消、媒体解码、转换、输出质量测试，因为这些功能尚未实现。

CI 为配置而非结果：应在最终提交上核验实际任务日志，不把本地 Linux 通过表述为所有平台通过。
