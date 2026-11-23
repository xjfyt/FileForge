# PNG 等比缩放（可选候选）

启用既有 `image-processing` feature；不增加 Cargo 依赖。JPEG 仍仅支持 info/transcode。

```sh
fileforge --root ./inputs --json image resize sample.png --format png --max-width 1280 --max-height 720 --output-root ./outputs --output resized.png
```

两个边界都必填且为正整数。fit 到框内，不裁剪、不填充；限制轴取边界，另一轴向下取整、至少 1 像素，因此极小图和极端长宽比并非数学上精确等比。默认不放大，显式 `--allow-upscale` 才允许；实际输出仍须满足 4096 单边/4M 像素预算。放大的框不必等于输出尺寸。无尺寸变化时保持所有像素样本（含隐藏 RGB），但仍重编码，文件字节及体积可能变化。

默认 `--algorithm lanczos3`，复用锁定 image 0.25.8 的可缩放滤波核。对未带 profile 的输入**假定 sRGB**，不是验证其真实色彩空间：先转线性光、预乘 alpha，滤波后反预乘并转换回 sRGB；Lanczos 负瓣可能产生振铃，alpha 和色彩钳制到有效范围并四舍五入到 8 bit。输出 alpha 量化为零时隐藏 RGB 清零，不保留原透明区秘密数据，但这**不是隐私擦除**。alpha 保留表示保留透明通道和滤波后的透明度，不表示原 alpha 数值逐个不变。

显式 `--algorithm nearest` 是像素中心最近邻，无混色、直接复制选中的 RGB/RGBA 全部通道（含隐藏 RGB）；它较快但可能丢失细节、锯齿或混叠，不能当作高质量照片缩小。映射为 `floor((dst_index+0.5)*src_size/dst_size)`。

缩放是有损采样，`output_matches_expected_pixels=true` 只确认编码后像素等于生成的重采样缓冲，不是与原图相等或视觉质量认证。实际变尺寸时 `expected_pixels_source=resampled_stored_samples`；no-op 时为 `input_stored_samples`，`resize.coordinate_mapping=identity`、`alpha_policy=preserve_all_input_stored_samples_including_hidden_rgb`，warning 明确未滤波或转色彩空间、所有隐藏 RGB 保留；尺寸变化时 fidelity 为 `resampled_stored_pixels`，losses 为 `resize_resampled_pixels`，不误报 crop。`resize` 包含算法、边界、放大许可、实际是否变尺寸、取整和 alpha 策略。输出可能更大，bytes_saved 可为负。之后可单独 optimize，optimize 本身保持像素与不增大契约。

静态非交错 PNG（1/2/4/8-bit 灰度/索引，8-bit 灰度alpha/RGB/RGBA，tRNS 仅限合法灰度/RGB/索引组合，不适用于灰度alpha/RGBA）现支持保留受限 sRGB/gAMA/cHRM、pHYs、tEXt，文本可能含私密信息；有 sRGB 时其他颜色声明必须一致。实际 Lanczos3 缩放只接受 sRGB 或未标记的假定 sRGB，gAMA/cHRM-only 即使 gamma=45455 也拒绝；nearest/no-op 或非重采样操作可保留它们。pHYs 保留密度，因此缩放改变物理尺寸。ICC/EXIF、动画、未知块等仍拒绝，不静默删除。8 MiB 输入/输出上限、4MP与 Policy 输入预算不变，详见 [PNG metadata 兼容契约](png-metadata-compatibility.md)。本命令仍是 PNG-only；JPEG/WebP 缩放另走 image transcode，image transcode PNG→PNG/JPEG/WebP 仍拒绝附属 metadata。不做 PNG ICC 色彩管理、OCR、自动方向修正或隐私清理。CLI 沿用 no-replace 输出发布；MCP 不新增写入工具。

浮点 RGBA 转换与可分离滤波需要完整缓冲，滤波器内部还有分配，输入尺寸预算不是硬 RSS 限制。无硬超时/进程隔离。仅局部普通图像测试，不代表 Windows/macOS 原生发布验证。

## 后端选择

先复用已有 image，不引入 fast_image_resize 的新依赖、SIMD 分支和额外像素/alpha 契约。不能仅凭库名宣称它更快或更小；本次未编译或实测 fast_image_resize。若真实大图性能不满足需求，应在相同 sRGB/预乘 alpha 语义下做对照，再决定是否替换。

## 真实本地测量（2026-11-06）

Linux x86_64，rustc 1.99.1，`release-small`（optimized + stripped），同一个执行环境。普通确定性合成图，每项独立进程 3 次，无 warm-up；wall 中位数包含启动、读取、完整解码/变换、PNG Best 编码、重解码核对、哈希及 Linux no-replace 发布，并非滤波器微基准。RSS 为子进程高水位，不含生成测试图的 Python；用小型 C 启动器避免父进程生成图的内存污染。共享主机存在噪声，数字不是性能承诺、也不是照片质量测评。

| 普通样本 / 输出 | 算法 | wall 中位 ms | 最大 RSS KiB | 输入 → 输出 bytes |
|---|---|---:|---:|---:|
| RGB 1920×1080 → 640×360 | Lanczos3 | 463.739 | 57424 | 861241 → 76352 |
| 同上 | nearest | 146.943 | 11344 | 861241 → 42121 |
| RGBA 2048×2048 → 512×512 | Lanczos3 | 602.192 | 108156 | 2158320 → 83757 |
| 同上 | nearest | 341.814 | 23164 | 2158320 → 70319 |
| RGBA 256×256 → 512×512，显式放大 | Lanczos3 | 99.235 | 11132 | 32360 → 19227 |
| 同上 | nearest | 21.168 | 5960 | 32360 → 4987 |

4M RGBA 默认滤波在该测量中约 106 MiB RSS，不能宣传为小内存或只占输入大小。样本内容导致不同压缩体积，nearest 更小不表示画质更好。不同尺寸、纹理、并发及 CPU 会改变结果。

相同工具链/特性 `release-small`，现有 PNG+JPEG 基线 3,956,200 bytes，新增缩放 3,986,848 bytes，增加 30,648 bytes（0.77%）。Cargo.toml/Cargo.lock 未改。基线和新版本分别清除本地 package 的 release 产物后编译，避免共享 target 缓存误复用；确认基线 capabilities.resize=false，新版本为 true。此处只比较可执行文件，不代表分发归档/所有平台体积。

复现：

```sh
cargo build --locked --profile release-small -p fileforge-cli --features image-processing
python3 scripts/bench-png-resize.py "$PWD/target/release-small/fileforge"
```

脚本支持 Linux 和 macOS，使用 Python 3 与 C 编译器。峰值 RSS 统一以 KiB 报告，逐项核对输出文件与发布回执。原始 Linux 数据见 `docs/evidence/png-resize-linux.json`。

## 已执行验证

- 默认特性 Rust build；默认特性 PNG/JPEG capability 测试。
- image-processing 特性真实 debug/release-small 编译、clippy `-D warnings`、fmt。
- 核心 PNG 13 个测试：现有 optimize/rotate/crop/reencode，加 fit/取整/预算、nearest 精确样本、no-op、sRGB 黑白线性平均约188、预乘 alpha 无红边、透明隐藏 RGB 清零、RGB 和 resize→optimize。
- CLI PNG 5 个测试、PNG discovery 1 个、JPEG processing/discovery 各1个，包括真实发布与 no-replace、报告语义、默认 Lanczos3/不放大、必填尺寸/算法验证、JPEG resize 拒绝。
- 不运行异常 ZIP/PDF、分发包审查或全 workspace suite；不代表未执行领域、跨平台原生、实际照片质量的验收。

独立复核后补充 no-op 回执回归：未滤波时不再报告隐藏 RGB 清零，像素对比来源改为输入；修正后重跑上述 PNG 核心/CLI 与 JPEG CLI 测试、fmt/clippy、release 编译及18次测量。

当前灰度/索引/tRNS 输入先展开为 RGB/RGBA8；1/2/4-bit 灰度精确映射全范围。no-op 仅保证重采样阶段不改已展开像素，不保留原位深/颜色类型、未使用调色板项/顺序或文件体积。PNG image transcode 仍仅接受无 metadata 的 RGB/RGBA8。
