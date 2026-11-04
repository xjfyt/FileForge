# ADR-0002：通过受监督独立进程隔离内容提取

- 日期：2026-11-04
- 状态：**提案，尚未实现或验收**；各平台方案需分别验证，不代表已有生产沙箱
- 范围：AnyDoc 的 DOCX/PDF → Markdown 窄范围提取；不涉及渲染、OCR、联网服务或通用转换
- 本地证据：[AnyDoc Rust POC](../anydoc-rust-poc.md)、[当前架构](../architecture.md)、[依赖决策](ADR-0001-dependency-selection.md)

<a id="背景与当前边界"></a>

## 一、背景与当前边界

当前 `fileforge-core` 仅提供路径策略、前缀探测、只读规划与批量调度，没有提取执行器、进程监督器、取消机制或输出事务。独立 POC 不属于根 workspace，也没有向 CLI 注册提取能力。

POC 使用 `anydoc::to_markdown_bytes`，限制输入为 8 MiB、返回 Markdown 为 4 MiB。返回长度检查发生在解析和分配之后，不能约束峰值内存。Linux Python runner 设置每进程 rlimits 和网络系统调用拒绝规则，但没有文件系统隔离或后代进程约束。已通过的合成 smoke tests 不证明生产安全性。

独立进程可以隔离崩溃并允许外部终止；**独立进程本身不是文件系统或网络沙箱**。Rust 内存安全也不能替代资源预算、依赖审计和 OS 权限隔离。

<a id="拟议决策"></a>

## 二、拟议决策

<a id="1-可信监督器与一次性-worker"></a>

### 1、可信监督器与一次性 worker

新增独立的提取 worker 可执行文件，固定 AnyDoc 及传递依赖版本，默认只启用所需离线 features。第一阶段每份文档启动一个 worker，完成或失败后退出，不跨任务复用解析器状态。

职责分离：

- core 负责准入、输入读取、任务取消、并发预算、报告和输出发布；不在自身进程执行 AnyDoc。
- 平台 launcher 在解析不可信数据前建立 OS 限制。启动失败应返回明确错误，不静默降级。
- worker 只接收指定格式和有界字节，调用 bytes API，返回有界结果；不接受调用方路径或自行寻找输出目录。

worker 从可信安装位置启动，不通过 shell 或任意 PATH 查找。清理环境变量，显式允许继承的描述符/句柄，不继承策略根目录、网络 socket、凭据或无关文件。

<a id="2-输入快照与有界-ipc"></a>

### 2、输入快照与有界 IPC

复用 `Policy::open` 返回的同一文件对象，不能重新打开原路径或调用上游 path helper。元数据大小只用于初步拒绝；实际读取必须限制为 `input_limit + 1`，超过即拒绝。

将接受的字节固定为本次任务输入，再通过 pipe 或受限只读句柄传给 worker。固定字节可防止解析期间再次读取变化后的源文件，但**不能证明复制期间源文件没有被并发修改**。不得宣称现有路径策略提供不可变快照、硬链接隔离或本地磁盘保证。

IPC 使用有版本、长度上限的协议：小型元数据帧加 Markdown 字节，而非无界 JSON 行。父进程并发排空 stdout/stderr，分别限制字节数，检查帧长度、UTF-8、结束状态及消息组合。日志不能混入结果协议；错误文案也应受限。

worker 返回的数据和路径均不可信。父进程决定输出位置，不按 worker 给出的任意路径读取、移动或发布文件。

<a id="3-输出事务"></a>

### 3、输出事务

只在私有 staging 区保存有界结果；协议完整、worker 成功退出且检查通过后才发布。超时、取消、崩溃、超限或协议损坏不得留下被当作成功的部分输出。

输出目录需要独立的句柄相对/no-follow 策略、冲突策略和同文件系统原子发布设计，不得把现有输入路径策略描述为已经实现的输出安全能力。禁止覆盖源文件；清理只能作用于本任务拥有的临时对象。

<a id="平台方案及未决门槛"></a>

## 三、平台方案及未决门槛

以下是设计方向，**均未由本 ADR 实现或在对应平台验收**。

<a id="linux"></a>

### 1、Linux

严格模式拟组合以下机制：

- 每任务 cgroup v2：`memory.max`、适当 swap 控制、`pids.max`，必要时 CPU 配额；用 `cgroup.kill` 终止任务进程集合。
- mount namespace：仅暴露必需的只读运行依赖，不暴露用户目录；确需临时文件时使用私有、有总量限制的空间。
- network namespace：不提供外部网络连接；关闭无关继承描述符。
- 去除 capabilities，设置 `no_new_privs`，安装针对目标架构验证的 seccomp 允许列表。
- 不需要子进程时拒绝创建；若解析器需要线程，应区分线程所需调用与任意派生进程权限。
- 保留 CPU、描述符、core dump 等 rlimits；`RLIMIT_AS` 可作为附加防线，但虚拟地址空间不是 RSS。

cgroup 写入需要真实委派/权限，namespace 可能被发行版或宿主限制。启动时检测所需能力；不能建立要求的严格模式时返回 `sandbox_unavailable`。不能因运行在容器内就假定已有上述限制。

`RLIMIT_FSIZE` 限制单文件，不限制总临时空间或 pipe 输出。CPU 配额限制使用速率，不等于累计 CPU 时间或墙钟截止时间。Landlock 可作为纵深防御，但受内核 ABI 和对象类型限制；其 TCP 权限不能单独证明所有网络访问都被禁止。

来源：[cgroup v2](https://docs.kernel.org/admin-guide/cgroup-v2.html)、[seccomp](https://kernel.org/doc/html/latest/userspace-api/seccomp_filter.html)、[no_new_privs](https://docs.kernel.org/userspace-api/no_new_privs.html)、[Landlock](https://docs.kernel.org/userspace-api/landlock.html)。内核文档明确指出系统调用过滤本身不是完整沙箱。

<a id="windows"></a>

### 2、Windows

拟用 AppContainer 或经过兼容性验证的 LPAC 建立文件/网络访问边界，默认不授予网络 capability，仅允许必要资源。Job Object 独立承担生命周期和资源控制，不能代替 AppContainer。

worker 以 suspended 状态创建，在恢复执行前加入配置完成的 Job Object。启用最后一个 job 句柄关闭时终止、job/process 提交内存限制、CPU 时间限制；不需要后代进程时限制 active processes 为 1。禁止 breakaway，验证 job 分配，显式指定可继承句柄，控制 job 的句柄本身不得被 worker 继承。

取消或截止时终止整个 job，等待退出后清理。对被宿主 job 管理的场景、句柄传递和受限进程启动进行原生测试。Windows 的 committed-memory 限制与 Linux 的内存计量并不相同，不能统一宣传为相同 RSS 上限。

来源：[Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects)、[提交内存限制](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_extended_limit_information)、[AppContainer 启动](https://learn.microsoft.com/en-us/windows/win32/secauthz/implementing-an-appcontainer)。

<a id="macos"></a>

### 3、macOS

拟优先评估带独立最小权限 App Sandbox 的签名 XPC helper，无网络 entitlement，通过字节或受限描述符接收输入。它需要 app bundle、签名、entitlements 和 XPC 集成，不是当前 Rust CLI 直接调用 `Command` 就能获得的能力。

继承父进程沙箱的命令行 helper 不等于拥有更窄的独立沙箱。不能将私有 Seatbelt API 或假定可用的 `sandbox-exec` 作为未经验证的长期生产承诺。

普通进程组可支持协作型 CLI 的超时终止，但后代可能逃离进程组。XPC 连接失效本身也不能证明正在解析的进程已经停止；必须另行设计和验证终止、清理及每任务隔离。

**硬内存上限仍是未决发布门槛。** RSS 轮询后终止是反应式限制，可能超调；Apple 的归档 `RLIMIT_RSS` 说明不能作为现代系统已具备可靠硬 RSS 限制的证明。若产品要求所有平台具有等价硬资源隔离，则在完成 macOS 方案前不得宣称达标。

来源：[XPC 服务与权限分离](https://developer.apple.com/library/archive/documentation/MacOSX/Conceptual/BPSystemStartup/Chapters/CreatingXPCServices.html)、[沙箱 helper 打包](https://developer.apple.com/documentation/xcode/embedding-a-helper-tool-in-a-sandboxed-app)、[归档资源限制说明](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/setrlimit.2.html)。归档文档需结合目标 macOS SDK 和原生实测，不视为当前兼容性认证。

<a id="超时取消和错误契约"></a>

## 四、超时、取消和错误契约

监督器拥有进程句柄、平台约束对象和单调时钟截止时间。取消、到期或输出溢出后，终止受控进程集合、关闭输入、回收进程并清理 staging。只有确认清理完成才报告清理成功；不能用丢弃任务句柄替代此流程。

线程超时、取消 future 或 `spawn_blocking` 并不能抢占正在运行的同步解析器。若选择 Tokio，`kill_on_drop` 仅作为兜底，仍需显式终止与等待；它不提供完整进程树约束。[Tokio 进程文档](https://docs.rs/tokio/latest/tokio/process/)

拟区分 `cancelled`、`deadline_exceeded`、`input_limit`、`output_limit`、`resource_limit`、`worker_crashed`、`protocol_error`、`sandbox_unavailable`、`malformed` 和 `needs_ocr`。仅有 SIGKILL/异常退出时不能猜测为内存超限，应保留 OS 证据和未知原因。

需要明确截止时间是否包含排队、源文件读取和发布，还是仅包含 worker 执行。当前路径策略不排除映射网络磁盘；不可中断的内核 I/O 也意味着不能保证任意文件系统上的绝对端到端返回时间。

<a id="最小可交付范围与验收"></a>

## 五、最小可交付范围与验收

拟先完成独立 DOCX/PDF worker、有界 IPC、输入/输出上限、显式取消、输出事务和全局资源准入，再接命令。8 MiB 输入、4 MiB 输出可以沿用为起始默认值；POC 的 1 GiB/10 秒 CPU/20 秒墙钟只作为待校准实验配置，不直接成为跨平台保证。

提取调度需要单独的并发与总内存预算。当前探测最多 32 个线程的设置不能直接变成 32 个高内存 worker；每 worker 有上限并不保证宿主整体安全。

建议先验收具有实际可用前提的 Linux 严格模式，再完成 Windows 原生方案。macOS 在上述门槛解决前保持实验性或不可用。能力查询应逐平台、逐约束报告实际可用/不可用/未验证，不使用笼统的 `sandbox=true`。

发布前至少验证：

- 内存耗尽、CPU 死循环、阻塞输入、stdout/stderr 洪泛、文件数量与总临时空间耗尽。
- 后代创建/逃逸、父进程死亡、取消与成功同时发生、启动失败、限制安装失败及清理失败。
- 文件和网络拒绝的真实行为，包括 inherited handles、Unix sockets、平台特有 IPC 和不必要的系统服务。
- 损坏 IPC、错误长度、截断结果、扫描 PDF、压缩炸弹与 malformed 文档。
- 输入并发修改、输出符号链接/reparse 竞争、源文件冲突、磁盘满和发布失败。
- 支持的 OS/架构原生构建及执行；交叉编译、静态审查或一个平台的 smoke test 均不代替它们。

<a id="后果"></a>

## 六、后果

增加一个小型可执行文件和平台 launcher 会带来打包、签名、IPC 与原生测试成本，但能把崩溃、资源消耗和权限边界从 CLI/core 中分离。相比先把解析库嵌入 core 再补超时，这条路线更容易明确失败状态和可验证保证。

本 ADR 只记录提案和发布门槛，不批准扩大格式、启用网络/OCR、引入外部渲染器，也不宣称 AnyDoc 或任何平台已通过生产沙箱验收。
