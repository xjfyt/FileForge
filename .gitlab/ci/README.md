# FileForge GitLab CI

推送与 Cargo 工作区基础版本一致的标签会自动创建流水线，例如 `v0.0.1`、
`1.2.3-alpha.1` 或 `v1.2.3-beta.2`。普通分支 push、手动 Web 触发和
MiWork 的四段版本及 GE 后缀不进入此流水线。发新版本时先更新
Cargo.toml 和 Cargo.lock，再推送标签。

默认 `CORE_BUILD_TARGET=all` 构建六个目标，每个目标一份
`fileforge-<版本>-<平台>-<signed|unsigned>.zip`。ZIP 包含桌面 CLI、
README 和原始许可材料。发行构建和许可收集共用 `native-webp`、`mcp`、
`pdf-render-native` 功能集合。Rust Word、PPTX 和富文本写入组件按需另编译，
外部渲染引擎单独配置。 [桌面 Office 组件](../../docs/desktop-office-runtime.md)

| 平台 | 构建与验证环境 |
| --- | --- |
| `linux-x64` | glibc 2.28，AMD64 manylinux 容器 |
| `linux-arm64` | glibc 2.28，ARM64 manylinux 容器，x64 Runner 需安装 ARM64 binfmt |
| `darwin-arm64` | Apple Silicon，macOS 12.0 部署目标，本机执行 |
| `darwin-x64` | Apple Silicon，macOS 12.0 部署目标，通过 Rosetta 执行 |
| `win32-x64` | Windows x64，MSVC 静态 CRT，本机执行 |
| `win32-arm64` | Windows x64 交叉构建，编译测试，ARM64 设备运行需另行验收 |

可用 `git push -o ci.variable=CORE_BUILD_TARGET=m1 gitlab <标签>` 只选两个
macOS 目标。也可将变量设为表中的一个平台。Windows/macOS 默认签名，
`CORE_SIGNING=unsigned` 跳过全部签名，`CORE_WINDOWS_SIGNING=unsigned`
只跳过 Windows 签名。Linux 使用无系统签名的模式。

## Runner 接入

在 FileForge 的 GitLab 项目中启用能匹配以下标签的受信任 Runner。
同一宿主上的目标在 FileForge 项目内通过资源锁串行执行。多个项目
共享宿主时，Runner 自身的并发配置限制该宿主的总负载。FileForge 使用 Runner
为本项目分配的独立 checkout，构建结束后由 Runner 清理。Cargo 下载、构建和
临时文件均写入本项目目录；macOS 和 Windows 只读取已准备的 Rust 工具链。
Linux 单个容器的硬上限为 4 CPU、8 GiB 内存、512 个进程，失败或取消时
只清理带当前项目和作业标签的容器。macOS Cargo 并行度为 1，Windows 为 4。

- `miwork-core-linux-x64` 使用 Bash、Docker 和 ARM64 binfmt。
  两个 Linux 目标均在该 Linux 宿主构建和打包。脚本拒绝在其他系统启动构建；
  ARM64 通过 QEMU 执行。使用 Runner 上已加载的 MiWork manylinux 2.28
  构建镜像启动独立容器，
  运行时锁定并记录实际镜像 ID。构建使用镜像内已安装的 Rust 工具链和
  FileForge 自己的 Cargo 目录。Cargo 使用 MiWork 同款 rsproxy 稀疏镜像，
  按 Cargo.lock 校验依赖。发布时容器还需能访问内部 GitLab HTTPS API。
- `miwork-core-darwin-arm64` 使用 MiWork ARM64 环境脚本、Xcode 工具、
  Rosetta 和 Python 3.11+。默认选择唯一可用的 Developer ID Application；
  多身份时设置 `FILEFORGE_CODESIGN_IDENTITY`。
- `miwork-core-windows-x64` 使用 MiWork Windows 环境脚本、Python 3.11+、
  Windows SDK 和 Visual Studio x64/ARM64 C++ 工具。签名自动选择证书库中
  唯一可用的代码签名身份。存在多张证书时，用
  `FILEFORGE_WINDOWS_CERT_SHA1` 指定证书。手动指定的证书默认从 CurrentUser/My
  查找，位于 LocalMachine/My 时设置 `FILEFORGE_WINDOWS_CERT_STORE=LocalMachine`。
  可选 `FILEFORGE_SIGNTOOL` 和 `FILEFORGE_SIGN_TIMESTAMP_URL` 覆盖 SDK
  自动发现和默认时间戳服务。私钥留在 Runner 证书库或钥匙串。

macOS 和 Windows 缺少 Python 3.11+ 时，在作业目录解压固定版本的
[Astral 独立 CPython](https://github.com/astral-sh/python-build-standalone/releases/tag/20261110)。
优先使用 npmmirror，传输失败时回退到上游仓库。脚本校验上游发布的 SHA-256，
直接运行目录里的解释器，作业结束后随 checkout 清理。

## 制品与发布

流水线按 check、package、release 执行。默认六个平台相互独立，单目标
失败不取消其它目标。构建报告区分本机、Rosetta、glibc 容器与仅编译。
作业制品保留 30 天，只包含检查报告。ZIP 在作业临时目录生成，完成后清理。

二进制受[分发审查](../../docs/license-packaging.md)约束。每个平台审查通过
后，受保护版本标签的作业才会把 ZIP 上传到 FileForge 的 Generic Package
Registry。建议为组件版本禁用重复包文件。流水线拒绝覆盖已有不同 SHA-256
的同名文件，上传后会下载并复验 SHA-256。Release 汇总已上传的目标；
`CORE_CREATE_GITLAB_RELEASE=false` 时只保留 Registry 包。当前分发审批、
内嵌许可和平台运行时审查仍有待处理，暂时只有构建报告可下载。
