# CLI v1 消费方验证向量

这里的 [vectors.json](vectors.json) 定义 FileForge 与 MiWork 或其他消费者可共用的离线 CLI 校验。夹具均为自制，适合在接入方 CI 使用。`fixtures/selected.pdf` 共 4 页，依次包含固定正文、非选页标记、空白页和使用不支持过滤器的内容流。`fixtures/broken.pdf` 有可识别头但没有交叉引用表。`fixtures/guide.txt` 有原始 CRLF。

`vectors_version` 独立于 `report_schema_version` 和 FileForge 软件版本。`fixtures` 以文件名映射固定 SHA-256。校验夹具字节后，将其复制到独立输入目录。在支持的系统上运行以下测试，默认和全 feature 构建使用独立 target 目录。

```sh
cargo test --locked -p fileforge-cli --test consumer_contract --target-dir target/check-contract-default
cargo test --locked -p fileforge-cli --all-features --test consumer_contract --target-dir target/check-contract-all
```

消费者可以按 `cases[].id` 选择其支持的路线。将 `--root <fixture-root> --json` 加到 `args` 前，以参数数组启动。核对进程的 `exit`、一份完整的 UTF-8 JSON 与 `report_schema_version`。若回执有 `status`，同时核对 `exit_code`。能力发现当前没有回执级退出字段。

- `expect` 的键为 JSON Pointer，匹配指向的值，其他字段允许按 schema 追加。
- `absent` 要求字段不存在，与值为 `null` 的 `expect` 不同。
- `stdout_excludes` 要求原始报告不含指定合成标记。读取用例不应修改源字节或发布文件。
- `publication` 用同一条 `args` 检查首次发布和碰撞。调用时额外附上 `--output-root <private-directory> --output <destination>`。Linux 支持的文件系统核对 `synced`。Windows 本地 NTFS 和 macOS 本地 APFS 核对 `unconfirmed`。再次执行同一向量核对 `collision`。首次产物还要对账 `outputs`、`publication.sha256`、`publication.bytes_published` 及实际文件字节。

细节与回退边界见 [CLI 集成契约](../../docs/integration-contract.md)。本套验证不启动外部渲染器、云 OCR 或 MCP 服务。相应路线、性能、保真及发行验收另有用例。
