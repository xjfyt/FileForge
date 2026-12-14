# GitHub Release 前置条件与失败关闭设计

## 一、范围与当前结论

这是设计文档，不是已启用的发布功能或发布授权。检查时间为 2026-11-04，
源码基线为 `890e7de00e21398cf4aa9e24ad16346b7227ccdd`，并查看了本地尚未提交的修改。
本地修改没有对应的最终远端提交，不能继承历史 CI 的成功结论。
本次没有创建 tag/Release、修改分发门禁、开启二进制归档/上传或推送代码。

**现在尚无足够证据满足“项目完整后才发布 v0.0.1”的条件。** 用户允许实施中修正
调研方案中不合理的安排，以实际效果为准；原始 A–D 是核对目标和缺口的参考，
不是不可修改的合同。最终完成标准应对齐用户实际目标、经验证的实现范围和明确
未完成事项，不能把假引擎实验、有限子集或 CI 全绿包装成完整产品。
详见[原始验收清单](milestone-acceptance.md)；其最新摘要是较早 SHA 的记录，
最终发布前应按最终源码和有理由的方案调整更新，保留未实现和未验证项。

当前可直接核验的其他阻塞：

- [六目标工作流](../.github/workflows/six-target-build.yml)有六种原生目标和 default/MCP
  两种变体，共 12 个 build job，但 `DISTRIBUTION_ENABLED` 明确为 `false`。
- 此次历史核对时，分发政策的项目授权尚未记录。2026-12-01 的 FileForge
  GitLab 构建和 Nexora 分发范围见[现行许可说明](license-packaging.md)。
  源码嵌入 notice、非 Cargo 代码与六个目标的原生运行库审查仍独立结算。
- [运行库报告](native-runtime-notice-review.md)仅为诊断，
  `diagnostic_only=true`、`distribution_allowed=false` 是设计要求，不能改写为批准凭证。
- 原始检查时工作区包版本为 `0.1.0`；当前 [Cargo.toml](../Cargo.toml)及
  Cargo.lock 的三个工作区包已统一为 `0.0.1`，CLI/MCP 版本断言跟随包版本。
  这只解决源码版本一致性，不是构建或发布验收；最终仍须重新构建并核对发布文件名，
  不能只给旧二进制贴新标签。
- 最低 Windows 10、macOS 12 和目标 glibc 2.28 系统/内核的原始产物实测仍不足。
  现代 runner 和静态 ABI 检查不等于这些最低系统的验收。

独立准备中的 tag-only CI 补丁不在该源码基线中。发布实现须以最终实际合入的
触发策略为准，不能假设补丁已经推送或运行成功。本文不解除该补丁的推送阻塞。

## 二、先完成验收，再启用分发

以下各项必须分别有可核验记录，任何未知、缺项或过期证据都阻止发布：

1. **产品完整性。** 对照用户实际目标，列出最终实现、负例和真实授权语料的验收证据。
   原始 A–D 可帮助检查正式协议与安全执行、读取格式与资源、真实转换/渲染及质量、
   验证/批量/Agent 扩展等缺口，但实施方案可按已授权的效果导向原则合理修正。
   记录调整理由、替代方案和验证结果，不必为每项技术计划调整重新请求批准。
   不能为了发布而把尚缺的核心效果删出清单；若调整实质改变用户目标或发布条件，
   再就具体差异确认。发布脚本只能核验记录，不能自行宣布范围缩减后即已完整。
2. **授权范围。** 将实际有效的分发授权及条件记录到现有政策中，绑定仓库、版本、
   完整性条件、目标/变体、发布渠道和访问范围。保持私有、无项目许可证及
   `publish=false`，不顺带授权开源、crates.io、其他仓库或网站分发。
3. **第三方与运行库。** 完成共同源码 notice 覆盖；按最终实际链接的工具链、SDK、
   静态对象、动态/传递依赖及随包资产补齐六目标审查。完整原始文本和准确来源必须保留。
   旧工具链、其他架构、独立重新编译的映射或“已安装”组件列表不能冒充实际链接证据。
   诊断 JSON 继续保留它的诊断语义，另用审查记录解决政策中的 blocker。
4. **最终提交。** 冻结完整 40 位 commit、Cargo.lock 哈希、版本、构建 profile、
   两种 feature 配置和固定的目标清单。任何代码、工作流、依赖或打包修改后重新验证。
5. **平台与质量证据。** 最终提交的质量/文档检查和 12 项原生 build/test/corpus 均成功，
   并以实际待发布二进制摘要关联最低系统、输出文件系统及约定的质量验收。
   若证据只支持更弱的平台承诺，应明确差异；涉及改变用户要求时再确认，
   不能以文案调整掩盖未达到的兼容性目标。

构建期间可以产生本地审计材料，但 Actions artifact、草稿 Release 的附件也会产生
可被相应访问者取得的副本。分发门禁必须在任何二进制归档上传之前成立，
不能声称“只上传到 CI/草稿”而绕过授权。

## 三、推荐工作流阶段

推荐使用一个 release-candidate 工作流的显式 job 依赖图，避免同时运行的三个独立
工作流之间发生“原生构建成功就立即发布”的竞态。质量检查、文档检查和原生构建
可以提取为仓库内共享脚本，但发布所需的所有 job 应处于同一个验证 DAG；不能
仅用独立工作流的显示名称或其他 SHA 的绿色状态充当依赖。
具体依赖为 preflight → quality/docs → native matrix → verify-assets → publish
→ verify-published。下面的 native-build 与 package 是**同一个原生 matrix job 的
连续步骤**，不是分配到两个 runner 的 job；二进制在分发门禁通过前只留在创建它的 runner。

1. **preflight（只读）。** 检查仓库身份、当前私有状态、请求版本、远端 tag 的
   peeled commit、工作区版本、政策证据和目标清单。`v0.0.1` 不存在时，不由
   Release API 自动创建 tag。非预期 tag、branch dispatch、fork 或版本不符均不可发布。
   手动运行默认只能检查；不要把任意字符串/布尔输入当成替代批准。
2. **quality 与 docs（只读）。** 执行现有 Rust CI 和文档/工作流/许可/运行库负控检查。
   明确逐项要求成功，不能用 `always()`、`continue-on-error`、neutral、skipped
   或仅一个汇总 job 的成功掩盖失败。
3. **native-build（不授予 Release 写权限）。** 每个 matrix job 明确依赖 preflight、
   quality 和 docs 成功。保留现有六目标 × 两变体、`fail-fast=false`、原生
   架构核验、Rust 1.99.0、release workspace 测试、corpus 和最终可执行文件审计。
   Linux 仍在记录的 manylinux_2_28 digest 内构建并强制 tmpfs 原子输出检查；
   Windows 保持静态 CRT，macOS 保持 12.0 deployment target。
   正式候选构建宜使用经验证的固定 image digest，而非仅记录 mutable `latest`。
4. **package/upload（同一原生 job 的末尾步骤，仍无 Release 写权限）。** 构建和
   所需原生测试完成后，在该 runner 本地运行许可收集器并核验政策、target/flavor/
   lockfile、运行库审查对应的二进制哈希和工具链。只有全部适用分发门禁成立、
   收集器退出 0 且报告允许分发，才在同一本地工作目录打包并上传。
   完整 license 目录随包保留，计算归档外层 SHA-256，生成该份归档的 manifest。
   artifact 名含 target/flavor/build run ID/build attempt，保存 upload 返回的 artifact ID；
   这是二进制**首次跨 runner/服务边界**，不存在门禁前的暂存上传。
   失败时只保留当前已允许的严格白名单诊断，不用 cache、隐藏 artifact、草稿附件
   或共享目录搬走二进制；诊断检查模式中 package/upload 始终跳过。
5. **verify-assets（无 Release 写权限）。** 依赖整个 native matrix 成功，因此包含全部 12 项
   本地 build/test/gate/package/upload 的成功，及其先行的 quality/docs 成功。
   下载冻结构建批次的确定 artifact ID，不按“最新成功”或名称通配捡取其他 run 的产物。
   检查下一节的精确集合、所有摘要和内容，首次成功时生成最终 release manifest 与
   SHA256SUMS，并将这两份原始文件保存到独立不可覆盖的候选 artifact，记录其 ID 和
   两份文件的 SHA-256。后续 publish-only 重试只读复用该候选，不能重新生成这两份文件。
   不在有写权限的机器上执行待发布二进制。不存在独立 package job 从另一 runner
   的本地 target 目录取文件，也不以再次编译代替同一已验证二进制的交接。
6. **publish（唯一写权限 job）。** 仅在前述所有 job 成功、完整性和分发授权仍有效、
   且最终 tag 仍指向同一 commit 时进入。重新检查 repo/visibility/tag/policy/manifest，
   创建草稿时先在发布说明的来源记录中写入冻结 commit、build run/attempt、候选
   artifact ID 与 manifest SHA-256，供中断恢复时核对候选身份；再上传全部附件，
   回读并验证，最后一次性发布。不是创建 Release 后再边编译边补包。
7. **verify-published（只读）。** 回读非草稿状态、tag、资产精确集合、大小及 digest，
   必要时重新下载核对 SHA-256。记录最终 URL、commit、冻结候选身份、独立的
   publisher run/attempt、资产 ID 与摘要，不把发布重试的 attempt 写回候选 manifest。
   发布返回超时或未知时先读状态，不能直接再创建/覆盖；未核验不宣称发布完成。

如果保留三个独立工作流而非单 DAG，必须另建只读汇总器：枚举并分页读取所有
必需 run/job，固定 workflow ID、event/ref、完整 commit 和 run attempt；等待每个
必需结果终结且成功，再交接固定 artifact ID。空列表、排队、超时、取消和缺失
均为阻塞，不是成功。tag-only 方案不应悄悄加 `workflow_run` 或 `release` 触发器。

上述方案要求有效授权已覆盖通过分发审查后的候选二进制 Actions 暂存；
只有最终 Release 发布依赖 12 项全部成功。任一矩阵失败时，已经合法上传的候选
归档不能被当作完整 Release。如果授权条件要求“全部目标验收完成前也不得上传
任何候选二进制”，则此方案暂不可启用，必须另行解决同一产物的验证/传递机制，
不能自行放宽授权。本项目当前分发暂停，因此两种情况下都不会上传二进制。

## 四、权限、触发与并发

- 默认 `contents: read`；只有最终 publish job 获得 `contents: write`，因为这是
  GitHub Release/asset 写入所需权限。它实际也能写仓库内容，不能把它当成仅资产权限。
- 跨 run 读取时单独给所需的 `actions: read`。不默认添加 `actions: write`、
  `packages: write`、PAT、持久密钥、OIDC 或仓库管理权限。
- checkout 使用完整冻结 SHA，禁用持久化 git 凭据。对执行的 actions 使用审核过的
  完整 commit；publish job 不 checkout 任意用户输入 ref，也不执行下载 artifact 的程序。
- 如最终采用 all-tags 的 tag-only 策略，所有 tag 可以触发检查，但只有明确批准的
  `v0.0.1` 能进入首发；这不是对未来所有 semver 标签的长期分发授权。
  `workflow_dispatch` 保留检查用途，默认不发布。
- 以 repo + release tag 为 concurrency group，使用 `cancel-in-progress: false`，
  避免新运行中断已经上传中的草稿。不能依赖并发队列顺序保证安全；每次重入仍要验证远端状态。
- 不能用 `GITHUB_TOKEN` 创建 tag 后假设 push 工作流一定启动。GitHub 对 token
  自身产生的大多数事件抑制递归触发，见[触发说明](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow)。
  不为绕过这一点擅自申请持久 token 或扩大访问。

## 五、资产清单与内容验证

若批准发布当前全部两变体，固定以下 12 个归档，不允许悄悄缺少一个平台或 MCP：

- 前缀 `fileforge-0.0.1` 与 `fileforge-mcp-0.0.1` 分别配六个 target。
- `x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、
  `x86_64-apple-darwin`、`aarch64-apple-darwin` 使用 `.tar.gz`。
- `x86_64-pc-windows-msvc`、`aarch64-pc-windows-msvc` 使用 `.zip`。

另发布 `SHA256SUMS` 和 `release-manifest.json`，共 **14 个手动上传资产**。
GitHub 自动生成的源码 zip/tarball 链接不计入这 14 个资产；不得把 Actions 外层 ZIP
当作真正的操作系统安装归档。签名、SBOM 或其他附件必须先纳入新的批准清单，
不能在精确资产检查后再临时添加。用户若明确只要默认变体，先相应冻结另一份清单。

`release-manifest.json` 至少记录 schema、repo、tag/version、完整 commit、
Cargo.lock 哈希、workflow/run/attempt、每份 artifact ID、target/flavor/features、
归档名/大小/外层 SHA-256、内部可执行文件名/大小/SHA-256、工具链/容器身份，
以及与这些摘要对应的审查和平台验收引用。不要放账户信息、私有绝对路径或完整环境变量。
SHA256SUMS 包含 12 个归档及 manifest 的摘要，不包含自身，避免循环摘要。

这里的 `workflow/run/attempt` 明确表示生成 12 份原生归档的冻结构建身份，
字段名使用 `build_workflow_id`、`build_run_id`、`build_attempt`，不是发布 job
当前的 `GITHUB_RUN_ATTEMPT`。单 DAG 方案要求 12 份归档来自同一 build run/attempt；
各份 artifact ID、归档原字节和摘要也固定。首次成功验证后，manifest 的原始 UTF-8
字节（包括字段顺序、空白和换行）及 SHA256SUMS 原字节不可再改；仅 JSON 语义相同
不足以替代摘要相同。候选 artifact ID 和两份原始文件摘要保存在原 verify-assets
成功运行的输出记录中，不写回 manifest 自身，避免 artifact ID/摘要的自引用循环。

逐份归档必须验证：

- 精确文件名、非零合理大小、外层摘要，target/flavor 唯一且集合完全等于预期。
- 单个确定根目录、常规文件/目录；拒绝绝对路径、`..`、链接、设备条目、
  重复或大小写冲突的路径、不安全解压目标及超大解压总量。读取元数据时不执行内容。
- 唯一正确命名的可执行文件，其实际格式/架构和摘要符合 manifest；tar 保留可执行权限。
- 内部 build-info、runtime-audit、license-audit、锁文件身份、CLI `--version` 的
  原生测试记录与预期一致。MCP feature 来自构建和真实协议测试证据，不能仅信命名。
- 完整 licenses/ 原始文本树及其逐文件摘要，不只打包顶层 THIRD-PARTY-NOTICES。
- 仅包含明确允许的文件。当前暂停中的打包步骤遍历 `dist` 文件，恢复前应替换为
  精确 allowlist；新增 raw log、link map 或其他文件不能因为落在 dist 就自动随包分发。

当前归档设计只有二进制的内部 SHA256SUMS，没有外层归档全局校验清单，
build-info 也没有独立的 release version。这些是正式发布前待实现的验证点。
校验成功证明字节与记录一致，不单独证明作者身份或重现构建；签名/attestation
需要单独设计与授权，不能在说明中提前声称已有。

## 六、草稿、重试及发布后的不可变性

GitHub CLI 的[创建文档](https://cli.github.com/manual/gh_release_create)说明，
缺失 tag 时默认会自动创建；将来实现应使用 `--verify-tag` 并另核对 peeled commit，
不能只依赖 `--target`。先 draft、全部上传、再发布，也符合 GitHub 对
[不可变 Release](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases)
的建议。本文不启用或修改仓库的不可变性/权限设置。

### 1、冻结候选与发布重试是两个身份

**候选身份**包含 repo/tag/commit、build workflow/run/attempt、12 个原生 artifact ID、
候选 artifact ID、manifest 和 SHA256SUMS 原字节摘要。publisher 必须从原来已经
成功的 verify-assets 记录恢复这一组确定值，再按 artifact ID 只读下载并核对；
不能只凭 artifact 名称、当前 attempt 或“最新成功”推导候选，也不能让任意输入
选择另一批字节。记录或原始 artifact 过期/缺失时，停止该候选发布，不以重建代替。

**发布执行身份**另记 `publisher_workflow_id`、`publisher_run_id`、
`publisher_attempt`、job ID、重试结果和远端 Release/asset ID，写入独立的运行审计
记录。它可以与冻结 build attempt 不同，不进入已冻结 manifest 或 SHA256SUMS。
发布重试仍重新核对 tag、授权、政策及有效性；这些检查通过只允许重试同一候选，
不能授权替换候选。原始候选验证状态不以“本次是否重新运行了构建”来判定。

因此，“拒绝混合 attempt”只禁止拼接不同**构建批次**的原生归档，不禁止同一
候选的第二次发布执行。如果某个失败的原生 matrix job 仅在 attempt 2 重跑，
其余 11 份来自 attempt 1，本设计拒绝组成候选；应重新运行全部原生矩阵并重新
通过验收，形成新候选，而不是修改已有 manifest 的 attempt 字段。

正例：run 100 / build attempt 1 的 12 份归档全部通过，固定 artifact IDs 为
1201–1212，候选 artifact ID 为 1300，manifest 摘要为 M。发布 attempt 1 上传
到第 5 份时中断。publish-only attempt 2 仍读取 ID 1300 的原始 manifest/SHA256SUMS
和 1201–1212 的原始归档，核对 M，确认草稿身份及已有 5 份摘要，只补 7 份归档
和其余缺失资产，再核验 14 个资产后发布。审计记录中的 publisher attempt 为 2，
manifest 中的 build attempt 仍为 1；不重新序列化或上传替代 manifest。

反例：11 份归档取 attempt 1、1 份取 attempt 2；publish attempt 2 把 manifest
的 build attempt 改为 2；按同名 artifact 找到重新打包后的文件；丢失 ID 1300 后
重新生成“内容一样”的 manifest；将发布超时误当作未创建并再次创建 Release。
这些情况全部阻止发布或先核验未知结果，不能冒充上述合法 publish-only 重试。

### 2、远端草稿与已发布状态核对

每次恢复上传前读取现有 Release 和完整资产列表：

- 已存在同 tag、同 SHA、同 manifest 的完整已发布版本时，只做验证并返回，不再重发。
- 现有草稿必须确属同一次候选，且每个已上传资产的名称、大小、状态和 digest 一致；
  只补缺项。同名不同摘要、其他发布者创建的草稿或无法确认身份时停止，禁止 `--clobber`。
- API 上传失败可能留下 `starter` 空资产，见[资产 API](https://docs.github.com/en/rest/releases/assets)。
  先核验具体资产状态，修复/删除只在已有授权范围内执行；未知结果不能盲目再次上传。
- 最终发布前，逐个确认状态为 uploaded，摘要和大小与本地相同。缺失 digest 时下载
  原字节自行计算，不能因为 HTTP 成功或显示文件名就认定完整。
- 发布后发现错误不移动 tag、不覆盖现有已发字节；报告错误并按授权准备更正版本。
  若启用不可变发布，附件和 tag 在发布后受保护，更需要先验证完整草稿。

任何失败都保留明确的“尚未发布 / 草稿部分完成 / 发布结果待核验”状态。
不要为清理现场擅自删除已有 tag、Release 或资产，更不能以失败为理由绕过许可门禁。

## 七、启用前必须新增的负控

未来实现应离线测试：缺任一目标/变体、重复资产、错误版本/SHA/lock hash、过期候选、
混合 build attempt、重写冻结 manifest、错误 feature、诊断报告伪装成批准、
未解决 blocker、缺 notice、篡改摘要、
归档路径穿越/链接/重复成员、二进制格式不匹配、跳过/取消 job、tag 被移动、错误仓库
或可见性变化、现有 Release 冲突、部分上传、starter 空资产和发布响应超时。
所有负控都必须保证不调用发布 API；手动 dry-run 也必须证明无 tag/Release/二进制上传。
同时添加正控：publisher attempt 改变而候选 ID、build attempt、12 份归档和两份
清单原字节均未变时，允许只读复用候选并恢复已授权的发布，不误判为混合构建批次。
本文件没有实现这些未来发布测试，也不能把现有诊断负控的通过当成发布流程已经验收。
