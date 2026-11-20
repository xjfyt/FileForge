# 位图像素测量

`image-processing` 构建提供像素比较、主色和测量裁剪。用 `capabilities.image_measurement` 确认实际构建的能力。输入格式显式选择 `png`、`jpeg`、`webp`、`bmp` 或 `gif`，比较时两个来源可各选不同格式。

```sh
fileforge --root /trusted/in --json image pixel-diff original.png result.jpg \
  --format png --rebuilt-format jpeg --grid 8 --top 6

fileforge --root /trusted/in --json image dominant-colors original.png \
  --format png --region 0,0,480,320 --top 5

fileforge --root /trusted/in --json image measure-crop original.png \
  --format png --region 20,30,120,130 --scale 2 \
  --output-root /trusted/out --output detail.png
```

每个来源上限为 4,194,304 像素、单边 4096、编码 8 MiB，并受 `--max-bytes` 限制。PNG 使用常见静态 PNG 准入子集，接受显式 sRGB 或无色彩声明的来源。JPEG 使用现有有界基线/渐进式解码、支持的 ICC 转 sRGB 和 EXIF 方向。WebP 使用现有无元数据的静态子集。BMP 使用有界静态像素解码。GIF 在解码前检查逻辑画布和首个图像矩形的大小及边界，仅测量逻辑画布上的第一帧。每个 GIF 来源回执包含 `frame_selection:"first_frame_only"`、`frames_decoded:1`，帧间时序、处置、后续帧和动画完整性不参与测量。BMP/GIF 解码样本和未标记的 PNG/WebP 按 sRGB 值处理。透明像素和 GIF 首帧未覆盖的区域均在 8 位样本空间合成到白色，热图和裁剪 PNG 不含原始元数据。BMP/GIF 只准入这三个测量命令。输入通过同一个 `--root` 各自准入，来源报告 SHA-256 来自实际解码的同批字节。界限适用于该 CLI 的测量路线，不代表运行环境的硬内存或过期取消限额。

## 像素差

- 默认要求方向处理后的宽高相同。`--resize-rebuilt` 允许用三角滤波把第二张图精确对齐到原图宽高。给 MiWork 适配器使用时，`--comparison-profile miwork` 采用同一自动对齐行为，默认请求 8×8 网格并返回至多 6 个最差区域，也可显式修改 `--grid` 和 `--top`。只有实际缩放时回执标为 `scaled:true` 并附带 `rebuilt_image_resampled` 损失。中间缓冲上限为 4,194,304 像素，以第二张图的宽乘原图的高计算。
- 每个像素取三个通道绝对差的平均值，向下取整。总体及区域差异为该值相对 255 的百分比，保留两位小数。网格沿两轴分成互不重叠的非空区域，尺寸小于网格时缩减对应网格轴。先按未舍入的差异排序，相同值保留从上到下、从左到右的顺序。网格轴范围为 1–32，`--top` 范围为 1–1024。
- `conversion.measurement` 返回两份来源的宽高、字节数和摘要，以及总体差异、实际网格尺寸和最差区域。可成对传 `--output-root /trusted/out --output heatmap.png`，差值 0–255 写入热图红通道，其他通道为零。热图采用[原子发布合同](atomic-output.md)，以回执知悉实际发布、持久性确认及摘要。缺少输出参数时只给测量回执。

## 主色

`--region x1,y1,x2,y2` 是方向处理后像素中从 0 起算的半开矩形，超出边界或空矩形返回 `image_region_out_of_bounds`。省略矩形时测量整图，`--top` 默认为 5。每通道量化为 4 位，按像素数降序将相邻色桶归并到首个已接受的色桶，相邻定义为三个量化通道的差都至多 1。计数相同时按各通道量化后的 RGB 顺序处理，最终同计数代表色保留合并顺序。返回代表色桶的中心 `#RRGGBB`、像素计数和占所选区域的百分比。主色只输出测量结果。

## 测量裁剪

`image measure-crop` 使用同一归一化与透明度处理，发布 RGB8 PNG。`--region` 接受有符号坐标，采用方向处理后像素中的半开矩形。部分越界时取与图像的交集，并在回执中记录 `requested_region`、`applied_region` 和 `clamped`。空请求在读图前报参数错误，完全越界返回 `image_region_out_of_bounds`。`--scale` 默认 1，范围 1–8。放大采用三角滤波并报告 `crop_image_resampled`。输出单边最大 4096，最多 4,194,304 像素和 8 MiB。发布沿用 PNG 热图的原子不覆盖行为，回执中的尺寸对应实际 PNG。

像素差表示输入经指定处理后的样本差异，色桶表示像素分布。它们适用于固定文件和像素管线的对照。视觉语义、认字和渲染保真需要各自的评估。
