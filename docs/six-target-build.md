# 六目标原生产物与最低系统验证

## 一、构建与产物范围

[六目标构建工作流](../.github/workflows/six-target-build.yml)在 Windows、macOS、Linux 的 x86_64 / aarch64 原生 runner 上构建，并实际执行 release workspace 测试和原创 corpus，不把交叉编译当作原生运行。固定 Rust 1.98.1；每个目标分别上传包含二进制、SHA-256、提交、工具链和测试报告的归档，Linux 还记录实际构建容器 digest。仅生成 Actions 构建产物，不创建 release、签名安装包或部署。

## 二、平台基线与静态审计

基线对齐 [MiWork e855b62 平台兼容性契约](https://github.com/xjfyt/MiWork/blob/e855b62b3c05205cb4d4fa1e3990c97298e2d9ad/docs/04-modules/24-multi-frontend-core/11-platform-compatibility.md)：Windows 10、macOS 12.0、GNU Linux glibc ≤ 2.28。Windows 使用 `+crt-static` 并检查 PE 架构、CUI、ASLR/NX；按 MiWork 的窄检查拒绝 VCRUNTIME/MSVCP/CONCRT 动态依赖及直接导入 `SetProcessDpiAwarenessContext`，不禁止 Windows 10 自带的 UCRT DLL，也不声称完整检查所有 API、延迟导入或动态加载行为。macOS 设置并检查最终 Mach-O 的最低版本为 12.0。Linux 使用对应架构的 manylinux_2_28 容器构建和执行测试；容器 `/tmp` 单独挂载最大 2 GiB 的 tmpfs（权限 1777），并设置 `TMPDIR=/tmp` 与 `FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1`，确保原子输出测试使用受支持的文件系统，不能以 overlayfs 不支持为由静默跳过。tmpfs 允许 rustup 引导程序执行，工具链及构建产物保留在该挂载之外；记录实际测试文件系统信息。这些测试不证明持久存储或断电行为。工作流审计最终 ELF 架构、GLIBC 符号版本、动态依赖及解释器路径；不是 musl 静态包。

## 三、原生执行与验证限制

runner 固定为 `windows-2022` / `windows-11-arm`、`macos-15-intel` / `macos-15`、`ubuntu-22.04` / `ubuntu-22.04-arm`。标签可用性受 GitHub 和仓库账户策略影响，排队或缺少 runner 不是构建通过。Windows/macOS 原生执行发生在这些较新系统上；Linux 容器使用宿主机内核。静态审计和现代系统测试不等于最低系统兼容性认证。

## 四、最低系统补充验收

正式承诺最低系统支持前，须在最终提交对应的原始产物上补做 Windows 10（两个架构）、macOS 12（两个架构）及目标 glibc 2.28 发行版/内核实机或虚拟机测试，记录 OS/build、架构、产物摘要、CLI corpus 和输出文件系统专项结果。Windows 使用本地 NTFS，macOS 使用满足权限要求的本地 APFS；Linux 按[测试指南](testing.md#实验性-linux-文件输出检查)运行 `FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1` 强制输出检查。至少验证 `--version`、capabilities、读入探测、CSV/XLSX 转换、DOCX/PPTX 提取及原子不覆盖输出。未执行或跳过的项目应明确标记，不能继承其他提交或其他系统的通过结论。
