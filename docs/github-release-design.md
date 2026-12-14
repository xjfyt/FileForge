# GitHub 构建和发行

GitHub Actions 使用[六目标原生工作流](../.github/workflows/six-target-build.yml)完成构建、验收和发行。`main` 当前的 FileForge 自有源码使用 [MIT 许可证](../LICENSE)。归档包含第三方组件时，仍须通过[二进制再分发审查](license-packaging.md)。尚未完成的通用或目标专属审查会阻止上传归档和发布 Release。旧版 GitLab/Nexora 的审查延期只适用于各自授权范围。

## 一、触发构建

在 GitHub 的 **Actions → Six-target native builds and release → Run workflow** 选择要验证的分支。使用 GitHub CLI 时执行以下命令。

```sh
gh workflow run six-target-build.yml --repo xjfyt/FileForge --ref main
gh run list --repo xjfyt/FileForge --workflow six-target-build.yml
```

手动运行只执行构建和验证，可查看许可审计及运行库诊断。检查时核对此次运行的完整提交 SHA、12 个目标与变体的结论和各自的 runner，避免引用其他运行或版本的结果。

## 二、版本标签和发行条件

推送 `vX.Y.Z`，或者带有 `-alpha.N`、`-beta.N`、`-rc.N` 后缀的版本标签，可走发行路径。标签的 `X.Y.Z` 须与 Cargo 工作区版本及锁文件中的 FileForge 包版本一致。带后缀的标签对应 GitHub 预发行。先确认标签名未被使用，再从 GitHub 仓库的新检出中，给已经验证的 GitHub 提交创建标签并单独推送该标签。GitLab 的内部提交和标签属于独立的发布历史。

Windows、macOS、Linux 的 x64/ARM64 各构建 default 和 MCP 两种变体。GitHub 归档无需提供 Windows Authenticode、macOS Developer ID 或公证凭据。Apple Silicon 的链接器可生成系统执行所需的临时 ad hoc 签名。平台、测试方式和最低系统验收范围见[六目标原生构建](six-target-build.md)。

每个目标在其原生 runner 完成编译、测试和产物检查。许可收集器返回成功且审计报告允许再分发时，才打包该目标并上传候选归档。Release 依赖同一运行批次及同一次尝试产生的全部 12 份归档，每份都须通过摘要和版本来源核验。需要重试矩阵时使用 GitHub 的 **Re-run all jobs**，让所有归档来自同一次尝试。

## 三、校验、发布与恢复

发行归档的文件名前缀为 `fileforge` 或 `fileforge-mcp`，并带对应的 Rust target triple。每份归档包含该变体程序、许可与来源信息。Release 附件另有 `SHA256SUMS` 和 `release-manifest.json`，可用于核对归档摘要、源码和构建批次。GitHub 自动提供的源码下载链接由平台生成。

构建作业只读访问仓库。最终发布作业获得写权限，核对标签仍指向构建提交，先创建草稿并上传完整资产，下载回读并核验后再转为已发布。汇总和发布阶段只读取归档，程序执行在原生构建作业内完成。

同一标签已经存在 Release 时，自动流程会停止。若历史运行留下部分草稿，维护者先检查现存资产、摘要及其对应的运行，再决定如何处理。保留既有标签和已发布资产的身份，变更后的二进制使用新的版本。只有 GitHub 显示 Release 已发布且附件通过回读，才算完成。

## 四、当前验收边界

2026-12-14 的首次 GitHub 公开仓库手动构建使用提交 `b49f0cabc33125adc3f88de270f9c9e76a34d9eb`。12 项原生矩阵均通过，生成 24 份许可与运行库诊断。GitHub 按手动验证规则跳过发行作业。[运行与验收回执](https://github.com/xjfyt/FileForge/actions/runs/49228526420)

源码许可证、平台检查和二进制再分发审查分别适用。源码内嵌 notice、随包数据和各目标原生运行库尚有审查项。现有 GitLab 发行和 GitHub 新发行分别依据各自的授权范围。首次符合条件的 GitHub 标签运行须以实际 job 结论、附件和回读为准。低版本系统实际兼容性另见[最低系统补充验收](six-target-build.md#四最低系统补充验收)。
