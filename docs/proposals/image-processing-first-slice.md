# 图片基础处理：最小切片与实施门槛

状态：最初方案及后续路线图；独立副本已写入 PNG 核心候选，并在 Linux/Rust 1.99.1 完成依赖锁解析与 7 个定向测试。当前实际范围与验证限制以 image-candidate-status.md 为准。原目录、远端及现有 CLI 能力未改变，不可直接合并推送。

## 建议范围

先做可选 `image-processing` feature，默认构建不含编解码依赖。第一批只处理显式 PNG，支持 8-bit、非交错、静态 RGB/RGBA：报告尺寸，PNG 重新编码、整数边界裁剪、90/180/270 度旋转和按包围框等比缩小。可按投入拆分，不应一次宣称全部支持。

PNG 重新编码不保证比原图小；应报告输入/输出字节、差值及比例。旋转/裁剪可保持保留像素的样本值，但裁剪丢弃内容和元数据剥离使文件级无损声明不成立。缩小是有损操作。首版选择明确的 nearest 采样作为无颜色混合切片；更高质量滤镜需单独处理预乘 alpha 与颜色空间，不静默启用。

第二批才接 JPEG：显式质量 1–100，重新编码有损，可能更大。必须先定义 EXIF orientation（按显示方向处理还是按存储像素）与 ICC/CMYK 行为。不能忽略方向后删除 EXIF，导致图像悄悄转向；不能静默丢弃 ICC 后保证颜色相同。PNG→JPEG 首版拒绝含 alpha 的输入，包括 tRNS；后续支持时必须显式选择背景色、定义合成颜色空间，不以黑色自动填充。JPEG→PNG 不恢复已损失信息。

GIF、WebP、APNG、动画、多帧、SVG、AVIF/HEIF、HDR、16-bit、调色板、OCR、远程 URL、递归批量、自动格式猜测均不在首版。不得只读取动画第一帧。路径限额不是进程沙箱。

## 现有接入点

- `crates/fileforge-core/src/lib.rs` 的 `Policy::open`：沿安全根句柄打开普通文件；必须在同一已打开句柄读取，不将路径重新交给 decoder。
- `core::embedded_image::check_png`：PNG CRC/结构子集门，不解压 IDAT；返回的 `image_decoded=false` 不可被入口检查改成 true。
- `core::jpeg_structure::check`：限定 baseline JPEG marker/table 检查，不验证 entropy。仅作为未来前置门，不是解码器。
- `core::sha256_bytes`：对实际输出字节计算哈希，不宣称来源认证。
- `fileforge-cli/src/file_output.rs` 的 `bytes_to_file`：复用已有二进制不覆盖发布回执，保留 unknown/not-durable 状态，不新写 `File::create` 发布器。
- `main.rs` 的显式参数、capabilities/formats 与文档须同步更新；feature 关闭时不宣告可处理图片；MCP 继续只读，不增加转换工具。

## 候选入口（尚不是可运行命令）

图片处理使用独立子命令避免把原 inspect 的前缀识别升级成解码承诺：

`image-info INPUT --format png` 返回结构证据；若没有实际完整解码，字段必须继续写 `image_decoded=false`。

`image-process INPUT --format png --to png --rotate 90 --output-root DIR --output NAME` 是待实现方案。只允许一个变换（重编码、旋转、裁剪或缩小），避免首版操作顺序歧义；无变换选项时明示为重新编码。

裁剪参数为 x/y/width/height，均为存储像素坐标；拒绝零尺寸、越界、加法溢出，不自动夹取。缩小参数是非零 max-width/max-height，保持比例，禁止放大，最终边至少 1 像素。旋转只支持 90/180/270；原始像素方向的约定必须在执行前文档化。输出仅显式文件；不将二进制写入终端或编码进 JSON。

## 必须先确定的边界

1. 有界读入：`min(Policy.max_bytes, 8 MiB)`，metadata 只是早拒绝，实际读取 limit+1 验证，不能只信文件长度。对当前 max_bytes 限额实现访问，不绕过 Policy。
2. 复用结构门后增加更窄子集检查：8-bit RGB/RGBA，非交错；APNG acTL/fcTL/fdAT 拒绝。首版拒绝 gAMA/cHRM/ICC/EXIF/文本等元数据，当前候选也拒绝 sRGB 声明（未来若支持必须定义保留/处理规则）；如此减少隐私和颜色转换歧义，而不是假装这些数据已安全清洗。是否允许 pHYs 要单独决定。
3. 每边不超过 4096、像素总数不超过 4,194,304；用 checked 运算检查输入、裁剪和目标尺寸。限制输出 8 MiB，与默认输入上限一致；报告 1 MiB 是未来 CLI 集成计划，当前核心未提供报告序列化接口。编码器必须写入有界 writer，在写入前检查累计值，不先编码任意大 Vec 再检查。
4. 4 字节 RGBA 单缓冲可达 16 MiB；源、目标、解码缓存和编码缓存叠加，不能把像素上限叫总内存上限。必须审查所选 image 版本的 decoder Limits 及支持情况，在任何像素分配前设限。需拒绝不支持严格限额的解码路径。无进程隔离时也不能声称硬 CPU/时间上限或可取消。
5. 真正完整 decode 后才设置 image_decoded=true；结构通过但坏 IDAT/截断 entropy 必须失败，不发布部分输出。输出编码成功后再完整解码验证尺寸/alpha（不能拿这一项当安全扫描）。
6. 内存中完成变换、输出编码、哈希和所有发布回执序列化后，才调用 bytes_to_file。发布结果未知不能重试，也不能删除目标。已有目标即使内容相同也不覆盖。
7. 不保留 EXIF/GPS/评论/缩略图/文本 metadata，不输出 metadata 内容进日志。首版优先拒绝不支持 metadata，后续剥离时必须明确报告。像素内容本身仍可能含人脸、地址、水印等隐私；不承诺净化或匿名化。
8. 非颜色管理实现不能保证视觉等价；alpha PNG 保持 alpha，不将透明像素转黑。隐藏在透明像素 RGB 中的数据如何处理必须明确，不应宣称所有隐私已移除。

## 依赖选择与许可证记录（不作为能力阻断）

用户最新决定：“不用考虑开源许可，考虑能力就行，后面有问题我自己会解决”。依赖选择优先能力，不因许可证类型阻断、排除 rimage/imagequant 或缩减功能；仍客观记录实际引入的依赖和已知许可信息，不把许可风险说成已经解决。

研究方向由父任务提供：image 顶层 MIT/Apache-2.0；rimage 顶层 MIT/Apache-2.0，但默认 quantization 可能引入 imagequant（GPLv3+ 或商业许可），另有原生 codec feature。这些是待核实的依赖说明，不是实施否决理由。应比较 image 与 rimage 的实际压缩质量、输出体积、性能、二进制增量和解码安全边界，再选择后端。optional feature 与关闭无关默认 codec 的建议是为了控制构建体积和攻击面，不是为了回避许可。PNG 首切片及 JPEG 后续顺序基于验证能力、方向/色彩与透明度安全边界，而非许可证。此处尚未核实具体版本及完整传递依赖，不称已完成依赖审计。

不得现在手写伪造 lock 校验值或将 `--locked` 测试失败说成已验证。后续在有工具链的隔离副本选定精确版本，生成真实 Cargo.lock，检查 cargo tree -e features 并记录锁定源码 LICENSE/NOTICE、SPDX、来源、版本及可识别的分发义务。imagequant 或原生 codec 可以因能力需要启用，不以许可类型作为否决理由；避免启用与所需能力无关的 codec。版本选择同时核实 Rust 最低版本及平台支持。

体积预算需测量相同工具链/平台下默认 release-small 与 feature-enabled release-small 的实际二进制字节，以及冷构建依赖/链接耗时；不能将 crate 下载体积当最终二进制增长。feature 关闭还需确认不链接 codec。

## 原始完整验收测试矩阵（未全部运行）

- 正例：自建可信 1x1/2x3 RGB 与 RGBA PNG；完整解码、旋转像素坐标、裁剪边界、等比尺寸、alpha 数值、精确输出哈希；输出更大仍如实报告。
- 格式：扩展名与显式格式冲突；PNG 签名但损坏 IDAT；CRC 错、截断、尾部字节、APNG、未知 chunk、ICC/EXIF/text、16-bit、palette、interlace 全拒绝。
- 预算：输入限额-1/等于/+1；声明巨大尺寸、像素边界；整数溢出；输出 writer 超限；decoder 拒绝 strict limits；失败无输出。
- 路径：绝对路径越根、..、中间和最终符号链接、非普通文件；沿用 Policy 平台测试，不以测试样本代替平台保证。
- 发布：已存在目标保留字节、相同输入输出路径不覆盖、同名并发碰撞、只读根、发布后未确认持久性和未知结果；JSON 成功/失败均不得携带图像载荷或 EXIF 原文。
- feature：默认功能与现有回归不变，启用功能的 help/capabilities 真实；MCP 不暴露转换；无新 HTTP/进程/插件调用。
- JPEG 后续：progressive、CMYK、orientation 2–8、ICC、APP/COM、restart、多帧与截断必须有明确拒绝或正确处理的测试；未经像素测试不支持。

## 后续必须执行的验证

默认和 feature-enabled 两条构建均须运行 fmt、clippy（warnings denied）、workspace tests 和真实 corpus；feature-enabled 另外跑本文矩阵。沿用 Linux/Windows/macOS 对不覆盖输出的原生专项，记录精确工具链、锁文件和提交。当前已存在 image-processing feature 与定向测试；已执行的命令和范围见 png-cli-candidate.md，不以定向样本通过替代本完整矩阵。

历史上初始阶段没有 cargo/rustc。此阻塞现已解除：独立候选已解析真实依赖、编译并完成 PNG 核心与 CLI 普通样本定向测试。当前实际功能、命令、限制和验证结果见 image-candidate-status.md 与 png-cli-candidate.md。本原始设计中的 JPEG/缩放等后续目标仍未实现；不将路线图视为已实现能力。
