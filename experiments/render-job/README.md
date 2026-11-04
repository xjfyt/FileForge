# RenderJob / LibreOffice 参数规划实验

状态：仅参数契约及自制假引擎测试，不是渲染后端。未接入主 workspace、CLI convert、MCP 或能力发现。无新增依赖，无项目许可证声明。**没有运行真实 LibreOffice、第三方文档或用户文档。**

## 公开接口及边界

- `RenderJob { input, output: Pdf, semantics: StaticExport }`：仅静态 PDF 导出意图，不代表逐动画步、首帧或与 PowerPoint 等价。
- `LibreOfficeConfig { executable, declared_build }`：构建标签仅调用方声明，未执行 `--version`、未验证二进制身份/信任/许可或支持的版本。
- `build_plan`：只查询路径元数据和构造 `OsString` 参数，不读取文件正文、复制输入、创建目录或启动程序。输出 `ValidatedPlan` 是检查时点的计划，**不是授权或隔离证据**。
- `execute_strict`：所有平台始终返回 `SandboxUnavailable`，无文件操作/进程启动。没有公开的 trusted/test 执行开关，也没有生产自管环境执行入口。

输入必须是既存工作目录内固定名称 `input.pptx` 的普通文件；引擎为绝对普通文件路径；逐级拒绝符号链接，Windows 路径检查也拒绝 reparse 属性；父目录跳转、相对路径、目录冒充文件均拒绝。`profile` 与 `out` 必须不存在，包括悬空链接。**这不是文件格式验证**：自制测试输入故意不是 OOXML。没有可执行位、ACL、可信安装、硬链接或挂载边界证明，不防同 UID 替换/TOCTOU。

当前 profile URI 编码仅在 Unix 实现（空格、`#`、`%`、UTF-8 字节逐字节转义）；非 Unix 计划返回 `UnsupportedPlatform`。Windows 的盘符/UNC/profile URI 与实际安装布局须专项实现和测试，不宣称六平台支持。macOS 在 Unix 代码分支，但本次仅 Linux 实测。

## 固定参数及官方语义

计划不经 shell、不接受额外参数或任意过滤器。固定输入过滤器 `Impress MS PowerPoint 2007 XML`，输出 `pdf:impress_pdf_Export`，独立 profile URI、明确 outdir 和固定输入名。`--headless` 只是无界面运行，**不是沙箱，也不等价于禁宏、禁止外部链接或断网**。以后执行器必须在隔离内安全创建专用 profile/out，并控制并发、环境、字体及源文件的有界暂存。

依据 [启动参数](https://help.libreoffice.org/latest/en-US/text/shared/guide/start_parameters.html) 与 [过滤器表](https://help.libreoffice.org/latest/en-US/text/shared/guide/convertfilters.html)，检查日期 2026-11-04，网页显示 LibreOffice **26.8 Help**（开发线）。`--infilter` 的官方措辞是“如可能强制指定类型”，不能把它当成安全验证；重复 convert-to/outdir 的最后值生效，所以接口不允许注入这些选项。Windows 官方 CLI 推荐 soffice.com，仍须单独验证。

[图像导出参数](https://help.libreoffice.org/latest/en-US/text/shared/guide/graphic_export_params.html) 列出 impress_png_Export、32 位 PixelWidth/PixelHeight/PageNumber，CurrentPage 对象不能通过命令行传递；该页没有给出所有稳定版本支持范围或 PageNumber 基准约定。因此本增量**不实现 PNG、页选取或自定义尺寸**，不从 latest 文档推断旧版兼容。真正执行前必须锁定可复现引擎构建并验证过滤器、页范围、隐藏页和静态效果语义。

## 假引擎测试与进程限制

integration test 的私有 `Fixture` 仅创建自制占位字节。私有执行 helper 固定选择 Cargo 编译的 `fake-render-engine`，不根据计划的 program 启动任意引擎。stdin/stdout/stderr 指向 null，无日志采集/无管道无限缓存；清空继承环境。假输出明确是 `FAKE OUTPUT, NOT A PDF`，不得解析为渲染成功。

测试覆盖固定参数、URI 转义、计划无写入、路径类型、符号链接/既存目标、构建标签、strict 拒绝、假引擎退出成功/非零、超时、启动前取消和运行中取消。超时/取消只 kill+wait **已知自制直接子进程**。没有后代进程测试或树回收证明；wait 不是面向恶意引擎的严格时限保证。测试 helper 对系统调用错误使用断言，未建立异常路径全部回收的保证，不能复用于真实引擎 supervisor。**所有结果都没有发布通路，连成功退出也只是 ExitedNoPublication**。不能从这些测试推断生产进程树、资源或文件系统隔离。

```sh
cargo test --manifest-path experiments/render-job/Cargo.toml --locked --offline
cargo fmt --manifest-path experiments/render-job/Cargo.toml --check
cargo clippy --manifest-path experiments/render-job/Cargo.toml --all-targets --locked --offline -- -D warnings
```

## 后续门槛

Linux 需要已获准、可验证的命名空间/只读挂载/网络隔离及委派的 cgroup 资源/进程树控制；当前缺失即 strict 拒绝，不绕过既有 bwrap 拒绝。Windows Job Object 负责资源/进程树但不等价于网络/文件访问控制，还需 AppContainer/令牌/ACL 及引擎兼容性验证；macOS 的签名沙箱 helper 或 VM 也需独立设计。跨平台可用性不能用一个 process.kill API 替代。

正式适配还需要受控 profile（宏/外链策略）、总磁盘/内存/CPU/进程预算、取消后树已终止证明、隔离内输出验证、限额检查与原子发布。输出验证器自身也是解析器，需要预算/隔离。用户自装 LibreOffice 的可选自管环境适配器应单独暴露明确风险契约，不得作为 strict 的自动退路。现有实验不提供它。LibreOffice 分发许可和字体许可仍须另行审查。

## 可复用的累计预算/生命周期核心

`lifecycle::JobGuard` 是纯 Rust、无平台系统调用的实验状态模型；可由未来真实监督器复用预算准入与事件顺序规则，目前尚未接入执行器。它不驱动时钟或进程，也不提供隔离证明或发布权限。

- `Limits` 限制累计输入字节、输出字节、日志字节及页数，以及整个监督阶段的相对时限。各计数相互独立，通过 `checked_add` 防溢出；刚好等于预算允许，超过拒绝。零资源预算只允许零量操作；零时限立即超时。
- `admit` 必须在受控读取/分配/写入之前调用；已准入的额度不退还，即使实际操作后来失败。它不限制 LibreOffice 自行读取、分配、生成日志或写入的数量。输出实际字节还须由未来监督器独立观测及 OS 限额约束。
- 调用方传入从同一启动点获得的单调 elapsed；不得重置起点。达到 deadline 即失败，时间倒退也失败。调用方不调用 tick/事件时模型不会自行超时；不能将这一接口宣传为强制终止或硬墙钟限额。
- 状态为 Running → AwaitingCleanup → ReadyForOutputValidation；任一失败锁定首次原因，需要停止时进入 StopRequired，收到退出后才能进入清理阶段，最终 Rejected。错误/重复/乱序事件不能恢复成功，预算失败也不能被较晚的退出码覆盖。Rejected 只表示结果不可接受，不证明进程已停止；即使无效事件提前进入该状态，外部监督器仍负责完成清理，不得因状态终止而跳过回收。
- `Cleanup::Confirmed` 是显式的**调用方事件声明**，不是凭证或隔离能力。当前仅模拟测试使用；未来必须由真实、经过验证的监督器产生。不得从公开枚举或 ReadyForOutputValidation 推导进程树已经安全，不能直接接到发布路径。该状态只表示可以安排后续隔离内输出验收；验收预算/失败及原子发布仍未实现。
- deadline 覆盖退出与清理观察之前的整个阶段；ReadyForOutputValidation 后需另行建立输出验证的预算。反复发送 terminal 事件按错误处理，不提供幂等成功语义。

新增确定性测试覆盖四类累计预算边界、计数溢出、零值、退出/清理乱序、重复事件、取消、时间倒退、deadline 包含清理、首次错误保持，以及 16,807 种五事件序列的失败不可恢复性质。本次仍仅 Linux 执行测试；纯核心无平台分支不等于其他平台 CI 已通过。

## 自动实验检查

主 workspace 的 `cargo test --workspace` 不覆盖这个独立 workspace。`Rust CI` 另设 Linux `render-job-experiment` job，固定 Rust 1.98.1，并执行 `cargo +1.98.1 test --manifest-path experiments/render-job/Cargo.toml --locked --offline`。步骤失败会令 job 失败，没有 continue-on-error、条件跳过或产物上传。

该 job 仅验证上述参数契约、自制假引擎以及非零退出、超时、取消、预算和生命周期失败路径，不运行真实 LibreOffice，不提供PDF/PNG渲染，不接入产品能力，也不改变许可或分发门禁。新配置尚需对应提交的 CI 实跑；Linux实验结果不能替代六平台产品验收或真实隔离验证。
