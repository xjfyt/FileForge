# PNG 核心候选状态

本文件替代首次设计文档中“尚无 Rust 源码”的历史描述。候选已在 Linux/Rust 1.99.1 编译，7 个定向测试通过，但**不是完整验收，不得直接合并或推送**。原目录和远端未修改。

## 已写入的候选代码

- `fileforge-core/image-processing` 可选 feature，默认关闭。
- 精确指定 `image = 0.25.8`，关闭默认 feature，只启用 PNG。因本切片只实现 PNG，JPEG 及 rimage/imagequant 后续按能力评估，不因许可排除。
- `image_processing::process_png(&Policy, &Path, Operation)` 明确 PNG 输入/输出，通过既有 Policy 安全根打开一次，实际限额读取，完全不写文件。
- `Reencode`、顺时针 90/180/270 度旋转、矩形裁剪；一次一种操作。
- 只接受 8-bit、非交错 RGB/RGBA，且 chunk 仅 IHDR/IDAT/IEND。文本、色彩描述、透明色键、动画等全部拒绝，不静默剥离。
- 输入最多 8 MiB、每边 4096、总像素 4 Mi；解码器设定尺寸限制和 best-effort 64 MiB allocation budget；不是硬内存或 CPU 限制。
- 有界 writer 最多 8 MiB 输出（与输入默认上限统一）；PNG Best/Adaptive 是压缩提示，不保证文件变小或最优；精确报告输入/输出字节和 bytes_saved（允许负值）。
- 编码后重新解码，逐样本验证尺寸、颜色类型和像素（包括 alpha 与全透明像素 RGB）；此举不是净化，隐私信息仍可能在像素中。
- 7 个定向测试全部通过：重编码、旋转/裁剪、参数和 writer 边界、RGB、Policy 限额/不写文件、输出再次处理与反向旋转逐通道恢复，以及资源错误分类。资源错误只构造 typed 错误，不耗尽内存。

## 性能与验收说明

候选固定进行一次输出完整重解码与逐样本比较：额外解码是 O(输出像素数)，比较也是 O(输出样本数)，输出 RGBA 在像素上限时额外验证缓冲最多 16 MiB；这还没有计入已保留的变换像素、编码字节、输入字节和 codec 临时分配，不是总 RSS 上限。PNG Best 压缩也可能增加 CPU 时间，目前不能称快速、低内存或已满足性能目标。

首候选暂时保留强制像素核对，以便查出实现错误。后续对可信典型小图/照片/大纯色图测量重编码、旋转、裁剪的 encode、验证和总耗时/峰值内存，才决定是否将生产路径的重解码核对改为显式选项；测试中的逐像素核对应继续保留。没有进行此测量。

普通样本验收以运行 Rust 测试为准，不以手工查看代码为通过：旋转测试使用 2×3 已知样本，核对三种顺时针方向的像素序列；重编码测试保留零 alpha 背后的 RGB 和半透明 alpha；裁剪只核对选中存储像素。样本不包含外部文件或受限归档，没有解码或审查 ZIP/PDF。

## 尚未接入或验证

已接入默认关闭的 PNG CLI：info/reencode/rotate/crop 与既有 bytes_to_file 不覆盖发布，详见 png-cli-candidate.md。核心 API 仍不写文件。没有 MCP 图片命令、缩放、JPEG 或其他格式支持。Linux 普通样本发布验证不代表其他平台或完整安全验收。

Cargo.lock 已由 Cargo 真实解析更新，新增 image 0.25.8 / png 0.18.1 等 PNG 依赖，未升级既有包版本。定向测试与核心 library Clippy 均通过；最新工作区重基并同步上游格式修正后，全 workspace 格式检查通过，只格式化 PNG 候选源文件，未改动无关代码。未测耗时、内存和二进制增量，未完成跨平台回归或依赖安全检查。

## 复核后的边界修正

编码输出上限已统一为 8 MiB，避免默认参数下生成的文件因 16 MiB 上限而不能再作为输入；若用户通过 Policy 选择更小输入上限，后续再处理仍须符合该更小上限。输出是受控 RGB/RGBA PNG，新增普通样本测试确认五种操作输出都可重新进入本子集；这不代表全部可能输入的穷举验证。

ImageError::Limits、codec 的 OutOfMemory I/O 错误、输入读取 OutOfMemory 及有界 writer 的 try_reserve_exact 分配失败，现归类为安全/资源拒绝（退出码 4），不再一律归为坏 PNG。writer 显式记录超限/分配失败，避免 codec 包装其 I/O 错误后丢失类别。其他 codec 错误仍为 codec 失败；上游若把资源问题包装为非 Limits/非 OOM 的普通解码错误，本候选无法可靠识别，须依赖锁定版本行为测试，不通过错误文本猜测。

分配错误测试覆盖可确定构造的 typed Limits/OOM 分支；未注入真实分配耗尽，也不主动耗尽运行环境内存。上述 typed 错误分类测试已通过。

## 官方 API 核对

通过文档浏览核对了 image 0.25.8 的 PNG decoder/encoder 源码及 Limits 定义：

- https://docs.rs/image/0.25.8/src/image/codecs/png.rs.html
- https://docs.rs/image/0.25.8/image/struct.Limits.html

使用的 API 包括 PngDecoder::with_limits(Cursor, Limits)、ImageDecoder::dimensions/color_type/total_bytes/read_image、PngDecoder::is_apng、PngEncoder::new_with_quality 和 ImageEncoder::write_image。Limits 需从 Default 创建后赋值，其 max_alloc 为 best-effort，不能称严格进程内存上限。API 文档核对不是编译成功。

实际依赖版本及 feature 图已由 Cargo 解析，源码许可审核、其他平台可用性和 MSRV 尚未验证；0.25.8 为候选精确版本，并非声称最新或完成漏洞审计。

## 本次实际验证（2026-11-06 UTC）

- 工具链：rustc 1.99.1，Linux。
- `cargo generate-lockfile` 与 `cargo fetch --locked` 成功；未绕过网络限制。
- `cargo test -p fileforge-core --features image-processing --locked --offline --target-dir target/check-png image_processing::tests -- --nocapture`：7 passed，270 filtered out。
- `cargo clippy -p fileforge-core --lib --features image-processing --locked --offline --target-dir target/check-png -- -D warnings`：通过。
- PNG 文件独立 rustfmt 检查通过。`cargo fmt --all --check` 仍有既有文件格式差异，不能报告全工作区格式通过。
- `cargo tree -p fileforge-core --features image-processing --locked --offline -e features` 与 metadata 解析成功。image 默认 feature 关闭，仅显式启用 PNG；moxcms/pxfm 是其传递依赖，不表示本候选执行色彩管理。

## 仍需后续验证

默认及 feature-enabled workspace 全回归、Linux/Windows/macOS 原生验证、依赖许可/安全审查及性能测量尚未完成。本轮未运行异常/畸形 ZIP、PDF、发布包审核，也未执行完整测试套件。没有改动原目录、创建独立 Codex 任务、推送或发布。
CLI/report/不覆盖发布已接入，性能测量与其他平台验证未完成；现有实现是可选窄子集 PNG CLI 候选。
