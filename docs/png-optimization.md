# PNG 无损体积优化（候选）

可选 `image-processing` feature 新增 `image optimize`，使用 oxipng 10.2.1，与 rimage 0.14 的 PNG 后端相同；并未引入 rimage CLI 或多格式解码器。

```sh
cargo run --features image-processing -p fileforge-cli -- --root ./inputs --json image optimize sample.png --format png --output-root ./outputs --output optimized.png --effort 2
```

输出目录必须已存在；沿用现有显式输入格式、路径 Policy、单叶文件名与原子 no-replace 发布。不会覆盖源文件，也不会把二进制图片输出到 stdout。默认不编译图片处理。

## 契约

- 仅静态、非交错 PNG：1/2/4/8-bit 灰度/索引与 8-bit 灰度alpha/RGB/RGBA，tRNS 仅限合法灰度/RGB/索引组合，不适用于灰度alpha/RGBA；现支持保留受限 sRGB/gAMA/cHRM、pHYs、tEXt，有 sRGB 时颜色伴随声明必须一致。其他块仍拒绝，不静默删除。详见 [metadata 兼容契约](png-metadata-compatibility.md)。输入/输出 8 MiB，最大边长 4096、最大像素 4M，Policy 输入限制另行生效。
- `reencode` 保留像素但可能增大；`optimize` 尝试减少字节，候选通过验证后只有严格更小时才使用，否则返回原始字节，因此成功输出不大于输入。不保证一定节省、固定压缩率或全局最优。
- `--effort 0..6` 默认 2，是计算投入，不是质量。无 `--quality`；不量化、不改尺寸、不缩位深、不转调色板/灰度、不去 alpha，也不改 alpha=0 下的 RGB。
- 优化候选重新通过结构准入、解码及颜色类型和完整像素逐字节比较，包括隐藏 RGB。优化后 PNG 仍能被同一严格处理流程接受。
- 回执提供 `optimization` 后端/版本/effort/软超时与不增大声明，以及 `changed`、`output_matches_expected_pixels`、`expected_pixels_source`、`color_type_preserved`、`metadata_policy`、bytes_saved、输出 SHA256。其他操作不附带 `optimization`。
- 像素验证字段的对比对象必须结合 `expected_pixels_source` 阅读：reencode/optimize 为 `input_stored_samples`，表示与输入解码后的像素相等，不能单凭此字段推断原位深/索引表示保留；rotate/crop 为 `transformed_stored_samples`，仅表示与旋转/裁剪后的预期像素相等，**不表示输出与原图逐像素相同**。裁剪仍丢弃选区外像素，旋转仍改变像素位置；`output_matches_expected_pixels=true` 是输出编码/解码验证，不是“操作未改变原图”的声明。
- `sanitized=false`。保留的 tEXt、像素或透明 RGB 中仍可能含私密信息；没有隐私擦除、ICC 色彩管理、OCR 或安全扫描。保留受支持 metadata、拒绝其他 metadata 均不等于隐私清理。

## 资源边界

oxipng 配置按像素布局限制 IDAT 最大解压大小；禁用默认 binary/parallel/zopfli features。5 秒 timeout 是合作式软超时：只跳过后续优化，不能中断正在执行的编码。后端仍会分配完整输出 Vec 与内部 buffer，最终长度检查并不限制这些分配。**无硬进程内存、硬墙钟超时或隔离保证**；不能将 BoundedWriter 或 max_decompressed_size 宣称为总进程内存限制。需要硬限制时必须另加受限工作进程。

## 验证范围

普通合成 RGB/RGBA 样本覆盖 effort 0/2/6、零/部分透明度、完整隐藏 RGB 保留、可再次处理、再次优化不增大及原样回退；CLI 检查真实文件发布、回执、已有文件不覆盖和 effort/quality 参数契约。只验证 PNG，不运行异常 ZIP/PDF 样本，也不代表跨平台原生发布验收。

```sh
cargo test -p fileforge-core --features image-processing image_processing::tests --locked --target-dir target/optimize-tests
cargo test -p fileforge-cli --features image-processing --test png_processing --test png_discovery --locked --target-dir target/optimize-tests
```

依赖记录：oxipng 10.2.1（MIT），锁定 Cargo.lock；选择直接后端是为了重用现有安全入口并避免额外 codec/像素转换，不以许可证限制用户功能。rimage 包装仍可作为未来多格式路线单独评估。

当前灰度/索引/透明键子集的 optimize 同时核对展开像素和原始 packed 样本（含重复颜色的索引身份），保留 IHDR 位深/类型、PLTE/tRNS 原字节及受支持 metadata。候选若改变 IHDR 位深/类型或 PLTE/tRNS 字节（包括裁掉末尾不透明 tRNS 值），即使像素看起来相同也丢弃并返回原字节；没有体积收益同样回退。metadata、解码像素或 packed 样本不一致则报错，不是回退条件。与此不同，reencode/rotate/crop/resize 会先展开 RGB/RGBA8，不能把其像素回读相等字段解释为保留原存储表示。
