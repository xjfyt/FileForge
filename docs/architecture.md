# 架构与报告契约

## 当前结构

```text
crates/fileforge-cli   clap 参数解析、命令分发、stdout/stderr、退出码
        |
crates/fileforge-core 路径策略、前缀识别、单文件报告、只读规划、批量调度
```

当前没有 GUI、服务端、插件加载器、外部转换进程或持久化任务队列。`fileforge-core` 不依赖 CLI，供后续调用方复用。当前处理路径不访问网络。

## 单文件流程

1. `Policy::new` 规范化根目录，并检查它是目录；Unix 打开并持有根目录描述符。
2. 将输入转换为根目录内的相对路径。拒绝 `..`、不支持的路径前缀和空路径；绝对输入必须以规范化根目录为前缀。
3. Unix 使用 `openat` 逐组件打开，并设置 `O_NOFOLLOW`；中间组件要求为目录，最终对象要求为普通文件。其他平台关闭探测能力并返回安全拒绝。
4. 读取文件元数据，以 `max_bytes` 检查大小。默认 64 MiB。该上限是输入大小准入条件，不是实际读取量。
5. 最多读取 `min(8192, max_bytes)` 字节，进行前缀判断。
6. 返回报告。成功探测也始终附带 `not_validated` 警告。

根目录本身在 `canonicalize` 阶段可以解析符号链接；输入路径组件不允许符号链接。根目录必须由可信调用方选定并保护，不能把这个策略视作通用文件系统沙箱。文件内容的并发改写不受阻止。

`plan` 复用探测；若探测失败，保留原失败和退出码；若成功，改为 `unsupported` / `3`，增加 `no_conversion_engine`。不会创建、覆盖或删除文件。

## 批量流程

`batch` 接收显式路径列表和工作线程数。输入数限制为 1–1024，请求线程数为 1–32，实际线程数为 `min(jobs, inputs.len())`。线程通过原子计数领取输入，结束后按输入索引排序。重复路径会被重复处理，不去重、不递归、不展开通配符（shell 自己的展开除外）。

单项失败不停止其他项。全部成功返回 `success/0`；混合成功失败返回 `partial/5`；全部失败且均为安全拒绝返回 `failed/4`；其他全失败情况返回 `failed/1`。工作线程 panic 返回 `worker_failed/1`，不能提供完整批量结果。

## 报告形状

`schema_version` 当前为字符串 `"1.0"`，属于发布前协议，尚不承诺稳定兼容。消费者应容忍新增字段，不应把 `duration_ms`、任务 ID 或平台相关错误文案写死在快照中。

| 单文件字段 | 当前语义 |
| --- | --- |
| `job_id` | 每次生成的 UUID v4 |
| `status` | `success`、`failed` 或 `unsupported` |
| `input.path` | 调用方提供的输入路径；有效 UTF-8 为字符串，Unix 非 UTF-8 使用无损编码对象，见下文 |
| `input.size_bytes` | 读取到的文件大小，未获得时为 null |
| `input.bytes_probed` | 实际探测字节数 |
| `input.detected_format` | 格式名称、`unknown`，或未完成探测时的 null |
| `input.evidence` | 成功探测时为 `prefix_only` |
| `outputs` | 空数组，当前不写输出 |
| `engine` | 常规探测报告为 `fileforge-prefix-probe` |
| `fidelity` | `not_applicable`，不声称保真度 |
| `warnings` / `diagnostics` | `{code, message}` 数组 |
| `losses` | 空数组，不代表执行过无损转换 |
| `duration_ms` | 探测耗时，毫秒；短任务可为 0 |
| `exit_code` | 本项退出码 |
| `requested_target` | 仅 plan 包含，原样记录目标字符串 |

CLI 参数错误、策略初始化失败、batch 参数/线程失败使用顶层错误信封，`input` 为 null、`engine` 为 `fileforge`，而非普通单文件 input 对象。批量成功生成报告时，顶层只有 `schema_version/status/jobs/reports/exit_code`，没有顶层 `job_id`；任务 ID 位于各子报告。`capabilities` 和 `formats` 另有查询响应结构。消费者应先根据命令与信封形状解析，不能假定所有命令共用同一结构。

## 路径编码（发布前契约）

JSON 不能直接承载任意 Unix 路径字节，因此 `input.path` 和 `outputs` 中每个路径元素使用同一字符串或对象联合类型：

- 路径可表示为有效 UTF-8 时，保留普通 JSON 字符串，例如 `"reports/example.txt"`。
- Unix 路径含非 UTF-8 字节时，使用 `{"encoding":"unix_bytes_hex","value":"..."}`。`value` 是原始路径字节的小写十六进制编码，不进行有损字符替换。

例如 Unix 文件名的字节为 `62 61 64 ff`，编码为 `{"encoding":"unix_bytes_hex","value":"626164ff"}`。消费者必须检查类型和 `encoding`，不能对对象调用字符串路径函数，也不能把十六进制文本直接当文件名。

这是一种**操作系统相关的路径表示**，不是通用跨平台路径或 URL。解码后的 Unix 字节只在相应文件系统、根目录和路径语境中有意义；不要默认可在 Windows 使用，不要因为收到报告就绕过路径安全策略。成功与失败报告、批量子报告都可能包含该联合类型。当前运行时 `outputs` 始终为空，虽已采用相同序列化器，但这不表示实现了输出写入。

代码还为 Windows 非 Unicode 路径定义了 `windows_utf16` 编码对象（`value` 为原始 u16 单元数组），其他非 Unix/非 Windows 平台使用 `os_str_encoded_bytes_hex`。这些平台分支尚未在本地实机验证；Windows 文件探测仍然失败关闭。未知 encoding 应明确拒绝解释，不做猜测。

## 后续扩展原则（尚未实现）

引擎适配、真实格式验证、转换计划、资源限制及输出事务应各有明确边界。先建立失败与损失报告契约，再接转换引擎；不能通过增加格式名称宣称转换完成。具体阶段见[路线图](roadmap.md)。
