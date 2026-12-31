# 六目标原生产物与最低系统验证

[GitHub 六目标原生工作流](../.github/workflows/six-target-build.yml)验证 Windows、macOS 和 Linux 的 x86_64 / aarch64 发行构建。手动运行是无签名的构建与验证入口。版本标签可在全部平台和变体通过[许可门禁](license-packaging.md)后发布 GitHub Release。触发方式、产物校验与发布恢复见[GitHub 构建和发行](github-release-design.md)。

## 一、构建与产物范围

每个平台分别构建标准 CLI 和启用 MCP 的 CLI，执行 release workspace 测试、原创 corpus 和可执行文件审计。固定 Rust 1.99.0。标签运行通过二进制再分发检查后，会上传带有对应 Rust target triple 的归档。全部候选通过核验后，GitHub Release 提供 12 份原生归档，以及 `SHA256SUMS` 和 `release-manifest.json`。Linux 归档保留实际构建容器信息。GitLab 的受保护发行使用[独立流程](../.gitlab-ci.yml)。

## 二、平台基线与静态审计

按各框架的实际系统安装名核对 Mach-O 直接依赖。Word 字体目录还会经 `fontique` 引入 Foundation。Foundation 与 AppKit 均为 `Versions/C`，CoreFoundation、CoreText、Security、SystemConfiguration 为 `Versions/A`，不可统一拼成 A 或接受任意版本。仅允许对应名称和版本完整匹配的系统路径，未知依赖仍阻断构建。参见 [Apple 开发者论坛的 otool 输出](https://developer.apple.com/forums/thread/835400)。两种架构均需用实际宿主验证。

Windows 宿主启用 Word 后，x64 原生作业生成过 135,216,748 字节的链接映射。映射属于运行器上的诊断输入，按行读取，总量上限 256 MiB，每行最多 1 MiB，读取大小需与打开时一致。对全部字节计算 SHA-256，并继续匹配三个静态 CRT 归档、目标架构、安装版本和摘要。不得将映射原文或本机库路径放入包或诊断报告。此限额不改变可执行文件和用户文档的大小限制。

Word 原生渲染通过系统字体目录使用 CoreText。两种 macOS 架构只识别系统安装名 `/System/Library/Frameworks/CoreText.framework/Versions/A/CoreText`。同名相对路径、其它版本、第三方目录、额外的运行时搜索路径仍不通过。Mach-O 校验失败只报告部署版本、未知依赖数量和搜索路径数量，不打印未识别的本机路径。部署目标保持 12.0，仍须在对应架构实跑单页 DOCX 转 PDF 并回读页树。

基线对齐 [MiWork e855b62 平台兼容性契约](https://github.com/xjfyt/MiWork/blob/e855b62b3c05205cb4d4fa1e3990c97298e2d9ad/docs/04-modules/24-multi-frontend-core/11-platform-compatibility.md)：Windows 10、macOS 12.0、GNU Linux glibc ≤ 2.28。Windows 使用 `+crt-static` 并检查 PE 架构、CUI、ASLR/NX；按 MiWork 的窄检查拒绝 VCRUNTIME/MSVCP/CONCRT 动态依赖及直接导入 `SetProcessDpiAwarenessContext`，不禁止 Windows 10 自带的 UCRT DLL，也不声称完整检查所有 API、延迟导入或动态加载行为。macOS 设置并检查最终 Mach-O 的最低版本为 12.0。Linux 使用对应架构的 manylinux_2_28 容器构建和执行测试；容器 `/tmp` 单独挂载最大 2 GiB 的 tmpfs（权限 1777），并设置 `TMPDIR=/tmp` 与 `FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1`，确保原子输出测试使用受支持的文件系统，不能以 overlayfs 不支持为由静默跳过。tmpfs 允许 rustup 引导程序执行，工具链及构建产物保留在该挂载之外；记录实际测试文件系统信息。这些测试不证明持久存储或断电行为。工作流审计最终 ELF 架构、GLIBC 符号版本、动态依赖及解释器路径；不是 musl 静态包。

## 三、原生执行与验证限制

runner 固定为 `windows-2022` / `windows-11-arm`、`macos-15-intel` / `macos-15`、`ubuntu-22.04` / `ubuntu-22.04-arm`。标签可用性受 GitHub 和仓库账户策略影响，排队或缺少 runner 不是构建通过。Windows/macOS 原生执行发生在这些较新系统上；Linux 容器使用宿主机内核。静态审计和现代系统测试不等于最低系统兼容性认证。

## 四、最低系统补充验收

正式承诺最低系统支持前，须在最终提交对应的原始产物上补做 Windows 10（两个架构）、macOS 12（两个架构）及目标 glibc 2.28 发行版/内核实机或虚拟机测试，记录 OS/build、架构、产物摘要、CLI corpus 和输出文件系统专项结果。Windows 使用本地 NTFS，macOS 使用满足权限要求的本地 APFS；Linux 按[测试指南](testing.md#实验性-linux-文件输出检查)运行 `FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1` 强制输出检查。至少验证 `--version`、capabilities、读入探测、CSV/XLSX 转换、DOCX/PPTX 提取及原子不覆盖输出。未执行或跳过的项目应明确标记，不能继承其他提交或其他系统的通过结论。

## 五、默认与 MCP 构建作业

GitHub Actions 六目标矩阵分别检查默认与 `mcp` 特性，共 12 个隔离的原生作业，均使用 Rust 1.99.0，原生文档转换随标准 CLI 构建与验收。两组任务在独立 runner 工作目录中执行完整 workspace 测试、原创 corpus 和最终二进制架构及平台基线审计。MCP 作业还通过 CLI 集成测试执行真实 stdio 子进程协议。

Linux 作业均运行于 glibc 2.28 容器和强制输出检查的 tmpfs 环境，Windows 均使用静态 CRT，macOS 均保持部署目标 12.0。依赖在准备阶段显式获取，构建与测试使用 Cargo `--offline`。独立的 Rust CI 使用 Rust 1.99.0 运行特性 Clippy 检查。最低系统实机验证仍须补做。

宿主 `full` 使用 `native-webp,mcp,pptx-render-native,word-render-native,runtime-notices`，Rust 固定为 `1.99.0`。GitHub 的[手动宿主验证](github-release-design.md#一触发构建)与标准矩阵独立。它先按目标执行 `cargo fetch --locked`，再离线编译。离线环境须预备当前锁文件包含的 WordCraft、Craft Libs 各提交及目标的 registry 包。旧锁摘要对应的 Git 缓存无法证明依赖已齐备。

用下列本地入口查看配置以及生成仅用于验证的构建回执。编译依赖须已进入 Cargo 缓存，输出目录须为新目录。`--check-only` 执行 Cargo 检查，省略时生成可执行文件。同架构的本机候选会核对[宿主能力并试转 DOCX](testing.md#标准检查)。GitLab 签名、归档、许可门禁和上传均走独立的受保护流程。

```powershell
python -B scripts/gitlab_build.py profile
python -B scripts/gitlab_build.py candidate --target win32-x64 --output target/local-fileforge-check --check-only
python -B scripts/gitlab_build.py candidate --target win32-x64 --output target/local-fileforge-candidate
```

Windows 完整组合含本机 C 依赖，使用已准备 MSVC 和 Windows SDK 的开发终端。已有同一源码、工具链与构建参数的 Cargo 缓存时，`candidate --target-dir` 可以复用该目录；仍通过 Cargo 生成或确认产物后再写出回执。

## 六、非二进制运行库诊断

`scripts/runtime_audit.py` 从同一实际产物生成 `runtime-audit.json`，绑定提交、目标、变体和二进制摘要；保留已识别的直接依赖、ELF解释器/GLIBC版本、Mach-O部署版本、PE链接器版本字节及可确认的工具版本。Linux在原manylinux容器内执行，记录实际容器digest。Windows工具链/SDK的完整选择和静态对象来源尚未识别，明确记为未知；该报告不代替原有兼容性检查。

报告只接受固定schema及依赖名称白名单；未识别名称仅计数，不上传原名称。只允许公开的标准系统依赖标识，不保留账户、工作目录、绝对私有路径、原始工具输出、环境变量或链接map。上传路径明确限定为 `dist/runtime-audit.json`，解析或校验失败令任务失败且不上传该报告；二进制归档上传由标签和许可审计单独控制。元数据中的 `distribution_allowed` 永远为false，完整静态对象、传递依赖和notice覆盖均未建立。详见[运行库证据与剩余限制](native-runtime-notice-review.md)。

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

此 profile 仅是可选本地构建方式，不启用二进制归档、上传或正式发布，也沿用当前许可门禁。采用该产物前，应对它本身运行版本/能力 smoke、原创 corpus、默认/MCP 路线测试和相应平台运行库审计；本地单平台通过不等于六目标或最低系统验收。
