# 可选 PNG CLI 候选

本切片保留默认关闭：`cargo build -p fileforge-cli --features image-processing --locked`。
默认构建没有 `image` 命令；`capabilities.png_processing.available` 为 false。
不是 JPEG/缩放/通用图像转换，不新增 MCP 工具。

## 命令

下面 INPUT/OUTPUT 是已存在、可信的目录；输出文件必须为单个 `.png` 叶文件名。

```sh
fileforge --root INPUT --json image info source.png --format png
fileforge --root INPUT --json image reencode source.png --format png --output-root OUTPUT --output packed.png
fileforge --root INPUT --json image rotate source.png --format png --degrees 90 --output-root OUTPUT --output rotated.png
fileforge --root INPUT --json image crop source.png --format png --x 0 --y 0 --width 100 --height 80 --output-root OUTPUT --output cropped.png
```

`--format png` 必填。旋转支持顺时针 90/180/270；裁剪坐标为零基存储像素，必须非空并完全位于源图内。源像素不会自动根据 EXIF 旋转。
info 同样完整读取并解码受限 PNG，但不重编码、不产生输出文件。返回宽高、通道、位深、输入字节及 decoded/sanitized 标识。
重编码不保证变小，允许 bytes_saved 为负；旋转保留所有通道，裁剪报告被丢弃像素数。

## 准入与限额

最初候选仅接受静态、非交错、8 位 RGB/RGBA 的 IHDR/IDAT/IEND。当前 PNG-only 操作还接受 1/2/4/8-bit 灰度/索引与 8-bit 灰度alpha，tRNS 仅限合法灰度/RGB/索引组合，不适用于灰度alpha/RGBA，并支持保留受限 sRGB/gAMA/cHRM、pHYs、tEXt，文本可能含私密信息；ICC/EXIF、动画和未知块仍拒绝，image transcode PNG→PNG/JPEG/WebP 仍使用原严格子集。颜色一致性、Lanczos3 限制和密度处理见 [当前兼容契约](../png-metadata-compatibility.md)。这是明确的窄子集，不是损坏文件鉴定或隐私清理。

输入受 `min(--max-bytes, 8 MiB)` 限制，输出最多 8 MiB；单边最多 4096，总像素最多 4,194,304。
PNG decoder 的 64 MiB allocation limit 是 best-effort，不是总进程 RSS 上限；没有硬 CPU/时间限制。
输入和变换/验证缓冲可能同时存在。编码后完整重解码并逐通道比较，包含 alpha=0 背后的 RGB。像素仍可能带私人信息，不做色彩管理/OCR/安全扫描。

## 文件发布与报告

复用 `file_output::bytes_to_file` 与既有 handle-relative atomic no-replace publisher：不覆盖已有文件，也不覆盖源文件。输入由 Policy 打开，不改写输入。输出目录必须预先存在且可信；文件系统/平台要求见 `../atomic-output.md`。
Linux 文件发布测试通过不代表 Windows/macOS 原生验收；published-not-durable 与 publication-unknown 仍由已有报告协议表达。遇到不确定发布状态不得盲目重试或删除目标。
二进制只到指定文件，不进入 stdout/JSON；报告包含输出 SHA-256、实际输入/输出大小、操作参数、告警及发布状态。info 人类模式只输出短摘要。

## 新增依赖

以下来自 Cargo.lock 和本地 Cargo metadata（许可证字段只作清单，不代表已完成 LICENSE/NOTICE/分发义务或安全审核）。CLI 接入没有在上一 PNG 核心候选之外新增依赖。

| 包 | 版本 | metadata 许可证 |
| --- | --- | --- |
| image | 0.25.8 | MIT OR Apache-2.0 |
| png | 0.18.1 | MIT OR Apache-2.0 |
| moxcms | 0.7.11 | BSD-3-Clause OR Apache-2.0 |
| pxfm | 0.1.30 | BSD-3-Clause OR Apache-2.0 |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT |
| byteorder-lite | 0.1.0 | Unlicense OR MIT |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 |
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| miniz_oxide | 0.8.9 / 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| simd-adler32 | 0.3.10 | MIT |

image 默认 features 关闭，仅 PNG；moxcms/pxfm 为其依赖，不意味着本候选调用色彩管理。
PNG feature 激活既有 flate2 的 Rust backend 依赖边；原工作区 zlib-rs feature 仍存在。Cargo 锁定全部版本，既有依赖未升级。
image/moxcms/pxfm metadata 宣告 Rust 1.85 左右最低版本；本轮只在 Rust 1.99.1 验证，未验证项目整体 MSRV。

## 普通样本

`crates/fileforge-cli/tests/fixtures/png/rgba-2x3.png` 为本地 Python 标准库 zlib/struct 编码的原创 2×3 RGBA 样本；像素依次为 `(1,2,3,0), (4,5,6,128), (7,8,9,255), (10,11,12,255), (13,14,15,255), (16,17,18,255)`。无外部来源或个人图像。
端到端测试调用真实 CLI，核对 info 不写文件、全部变换输出与 core 精确字节一致、摘要、重复输出不覆盖、输入不变，以及缺格式/不支持格式/正常样本超限/错误裁剪参数的失败。
不运行畸形 ZIP/PDF 或发布包审核；不把定向样本验证说成全工作区、性能、安全或跨平台验收。

## 实测结果（2026-11-06 UTC，Linux/Rust 1.99.1）

- `cargo test -p fileforge-cli --features image-processing --locked --offline --target-dir target/png-cli --test png_processing --test png_discovery`：4 passed。
- `cargo test -p fileforge-cli --locked --offline --target-dir target/png-default --test png_discovery`：1 passed，确认默认功能不可调用。
- `cargo test -p fileforge-core --features image-processing --locked --offline --target-dir target/check-png image_processing::tests`：7 passed，270 filtered out。
- `cargo clippy -p fileforge-cli --all-targets --features image-processing --locked --offline --target-dir target/png-cli -- -D warnings`：通过；这只编译检查其他测试，不执行它们。
- 所有本次修改的 Rust 文件独立 rustfmt 检查通过。最新工作区随后修正了 `crates/fileforge-cli/tests/cli.rs` 的既有排版，重基副本同步该上游修改后，全 workspace `cargo fmt --all --check` 通过；PNG 补丁不包含该文件。
- 未执行全测试套件、畸形 ZIP/PDF、发布包审核或其他操作系统原生测试。没有推送。

报告回归修正：成功变换的 `input.detected_format` 明确为 `png`；共享文件发布的人类摘要现在同时显示 warnings、losses、diagnostics。普通 2×3 裁剪到 1×2 样本验证 JSON 和人类输出均报告丢弃 4 个存储像素，且两种报告模式产出 PNG 字节一致、源文件不变。

## 最新工作区重基

PNG 候选以父任务标识为 `9a850e8` 的当前 FileForge 工作区逐文件复制建立独立副本；该目录不含 Git 元数据，因此 commit 身份由父任务提供，实际重基依据为复制时文件内容/哈希清单。没有改写原工作区。
只向当前源码添加 PNG 功能，不回滚既有 MCP、DOCX 或 ASCII JSON 性能实现及其测试。Cargo 从当前 Cargo.lock 增量解析，只新增 11 个 PNG 包版本；保留 fileforge-core 的 serde_json 依赖边，无既有包版本被移除或升级。
独立 target 目录分别隔离 default、PNG、PNG+MCP，避免不同 feature 产物相互覆盖。

重基后实测：PNG 核心 7 passed（276 filtered out），PNG CLI 4 passed，默认关闭发现 1 passed；`mcp,image-processing` 联合 feature 下 PNG CLI 4 passed 与 MCP CLI 4 passed。既有 ASCII JSON 性能回归 2 passed，确认新候选保留优化实现及其测试。default/PNG CLI all-targets Clippy 通过；联合 feature 的 workspace all-targets Clippy `-D warnings` 通过。联合检查发现并修复了 PNG 测试辅助函数的常量 chunks_exact lint，未修改业务语义。以上均为定向测试，未运行完整 suite、畸形 ZIP/PDF 或发布包审核。
