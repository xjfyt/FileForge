# 六目标原生产物与最低系统验证

**当前分发状态：暂停。** 项目当前保持私有且不设置项目许可证；二进制分发尚未获得明确授权，再分发审查也未完成，工作流显式关闭所有二进制归档和上传；12 项默认/MCP 原生编译、测试、静态检查继续执行，仅分别上传许可审计 JSON 和严格白名单的运行库诊断 JSON。构建测试通过不代表允许分发。下文的二进制归档是门禁解除后的设计，当前不会生成；既有历史产物未删除。恢复还须通过[许可门禁](license-packaging.md)，不能仅切换工作流开关。

## 一、构建与产物范围

[六目标构建工作流](../.github/workflows/six-target-build.yml)在 Windows、macOS、Linux 的 x86_64 / aarch64 原生 runner 上构建，并实际执行 release workspace 测试和原创 corpus，不把交叉编译当作原生运行。固定 Rust 1.98.1；当前仅保留编译、测试与审计诊断。许可门禁解除后，各目标才会分别打包并上传包含二进制、SHA-256、提交、工具链和测试报告的归档，Linux 归档还将记录实际构建容器 digest。届时也仅提供 Actions 构建产物，不创建 release、签名安装包或部署。

## 二、平台基线与静态审计

基线对齐 [MiWork e855b62 平台兼容性契约](https://github.com/xjfyt/MiWork/blob/e855b62b3c05205cb4d4fa1e3990c97298e2d9ad/docs/04-modules/24-multi-frontend-core/11-platform-compatibility.md)：Windows 10、macOS 12.0、GNU Linux glibc ≤ 2.28。Windows 使用 `+crt-static` 并检查 PE 架构、CUI、ASLR/NX；按 MiWork 的窄检查拒绝 VCRUNTIME/MSVCP/CONCRT 动态依赖及直接导入 `SetProcessDpiAwarenessContext`，不禁止 Windows 10 自带的 UCRT DLL，也不声称完整检查所有 API、延迟导入或动态加载行为。macOS 设置并检查最终 Mach-O 的最低版本为 12.0。Linux 使用对应架构的 manylinux_2_28 容器构建和执行测试；容器 `/tmp` 单独挂载最大 2 GiB 的 tmpfs（权限 1777），并设置 `TMPDIR=/tmp` 与 `FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1`，确保原子输出测试使用受支持的文件系统，不能以 overlayfs 不支持为由静默跳过。tmpfs 允许 rustup 引导程序执行，工具链及构建产物保留在该挂载之外；记录实际测试文件系统信息。这些测试不证明持久存储或断电行为。工作流审计最终 ELF 架构、GLIBC 符号版本、动态依赖及解释器路径；不是 musl 静态包。

## 三、原生执行与验证限制

runner 固定为 `windows-2022` / `windows-11-arm`、`macos-15-intel` / `macos-15`、`ubuntu-22.04` / `ubuntu-22.04-arm`。标签可用性受 GitHub 和仓库账户策略影响，排队或缺少 runner 不是构建通过。Windows/macOS 原生执行发生在这些较新系统上；Linux 容器使用宿主机内核。静态审计和现代系统测试不等于最低系统兼容性认证。

## 四、最低系统补充验收

正式承诺最低系统支持前，须在最终提交对应的原始产物上补做 Windows 10（两个架构）、macOS 12（两个架构）及目标 glibc 2.28 发行版/内核实机或虚拟机测试，记录 OS/build、架构、产物摘要、CLI corpus 和输出文件系统专项结果。Windows 使用本地 NTFS，macOS 使用满足权限要求的本地 APFS；Linux 按[测试指南](testing.md#实验性-linux-文件输出检查)运行 `FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1` 强制输出检查。至少验证 `--version`、capabilities、读入探测、CSV/XLSX 转换、DOCX/PPTX 提取及原子不覆盖输出。未执行或跳过的项目应明确标记，不能继承其他提交或其他系统的通过结论。

## 五、默认与可选 MCP 两类产物

六目标矩阵分别构建默认与 `mcp` 特性两种变体，共 12 个隔离的原生任务，均使用 Rust 1.98.1。门禁解除后，默认变体的归档名称将保持 `fileforge-<target>`，不启用 MCP；特性变体归档将明确命名为 `fileforge-mcp-<target>`。两种产物在独立 runner 工作目录中分别构建，均执行完整 workspace 测试、原创 corpus 和最终二进制架构/平台基线审计，只有许可门禁解除后才分别打包、上传二进制及摘要与变体信息，不能互相覆盖或混用验证结论。MCP 变体还通过 CLI 集成测试执行真实 stdio 子进程协议；默认变体测试明确的不可用行为。

Linux 两种变体均运行于 glibc 2.28 容器和强制输出检查的 tmpfs 环境，Windows 均保持静态 CRT，macOS 均保持部署目标 12.0。依赖在准备阶段显式获取，构建与测试使用 Cargo `--offline`；这表示 Cargo 不需要联网解析或下载，不是操作系统网络沙箱承诺。原有工作流另增加 Rust 1.98.1 特性 Clippy 检查。每个变体的最低系统实机验证仍须补做，不能从当前 runner 的通过结果推断。

## 六、非二进制运行库诊断

`scripts/runtime_audit.py` 从同一实际产物生成 `runtime-audit.json`，绑定提交、目标、变体和二进制摘要；保留已识别的直接依赖、ELF解释器/GLIBC版本、Mach-O部署版本、PE链接器版本字节及可确认的工具版本。Linux在原manylinux容器内执行，记录实际容器digest。Windows工具链/SDK的完整选择和静态对象来源尚未识别，明确记为未知；该报告不代替原有兼容性检查。

报告只接受固定schema及依赖名称白名单；未识别名称仅计数，不上传原名称。只允许公开的标准系统依赖标识，不保留账户、工作目录、绝对私有路径、原始工具输出、环境变量或链接map。上传路径明确限定为 `dist/runtime-audit.json`，解析或校验失败令任务失败且不上传该报告；二进制上传仍关闭。元数据中的 `distribution_allowed` 永远为false，完整静态对象、传递依赖和notice覆盖均未建立。详见[运行库证据与剩余限制](native-runtime-notice-review.md)。

离线负控运行 `python -O scripts/test_runtime_audit.py`。合成格式测试和本地通过只证明诊断程序行为；精确提交对应的12项CI仍须实际运行，不能提前声称真实运行库许可或引擎许可获批。

## 七、可选的本地小体积构建

默认 `release` 配置和现有六目标工作流不变。可显式选择 `release-small`：仅继承 release 后设置 `strip = "symbols"`，不启用 LTO、不改变优化级别、目标 CPU、panic 策略或任何输入/输出安全预算。

```sh
cargo build --locked --offline -p fileforge-cli --profile release-small
./target/release-small/fileforge --version
./target/release-small/fileforge --json capabilities
python3 -O tests/corpus/corpus.py --binary target/release-small/fileforge --report /tmp/fileforge-small-corpus.json
```

Windows 可执行文件为 `target/release-small/fileforge.exe`；显式 `--target` 或 `CARGO_TARGET_DIR` 会改变产物位置。`--offline` 要求依赖已缓存，不表示运行时 OS 网络隔离。需要 MCP 时另外添加 `--features mcp`，并为不同变体选用独立 target 目录。

**代价是诊断能力下降。** `symbols` 会按平台支持移除符号表及调试信息；panic 回溯、性能分析和调试可能只剩地址或 `<unknown>`，不能把它当成安全加固或混淆措施。发生故障时，使用默认 release 重现，或覆盖 `CARGO_PROFILE_RELEASE_SMALL_STRIP=none` 并按需设置 `CARGO_PROFILE_RELEASE_SMALL_DEBUG=1` 生成诊断构建。另一次编译不能保证与已分发二进制地址相同；需要精确离线符号化时，应保留同一构建的匹配符号与二进制身份。Windows PDB/macOS dSYM 的实际生成和可用性须原生核实，不能从 Linux 推断。详见 [Cargo profile 文档](https://doc.rust-lang.org/cargo/reference/profiles.html#strip)和 [rustc strip 诊断警告](https://doc.rust-lang.org/rustc/codegen-options/index.html#strip)。

此 profile 仅是可选本地构建方式，不启用二进制归档、上传或正式发布，也不改变当前分发暂停及许可门禁。采用该产物前，应对它本身运行版本/能力 smoke、原创 corpus、默认/MCP 路线测试和相应平台运行库审计；本地单平台通过不等于六目标或最低系统验收。
