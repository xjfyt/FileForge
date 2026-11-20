# 微信桌面聊天导出 ZIP

使用 `wechat-export` 显式解析用户提供的桌面聊天导出 ZIP。结果总是单份 JSON。`capabilities.wechat_export` 报告当前构建的入口、范围和上限。

```sh
fileforge --root /trusted/input --json wechat-export chat.zip
```

可加 `--expect-sha256 HEX`，解析前按实际读入的整份 ZIP 校验。`input.sha256` 标识本次处理的实际归档字节。已知文件名和消息语法用于识别候选，报告不验证内容来源或身份。

## 输入与输出

- 在 ZIP 内匹配 `聊天记录.txt`、`chat history.txt` 和 `chat_history.txt` 的 basename，ASCII 字母忽略大小写，允许嵌套会话目录。每份条目保留内部路径与会话边界，按 ZIP 目录顺序返回。其他名称的 TXT 不进入消息解析。MiWork 现有读取器还支持可解析的改名 TXT，接入时单独保留该路线。
- TXT 先按 UTF-8 读取，失败时尝试严格 GB18030。解析 `发送人 / 时间 / 正文` 或同一行的 `发送人 时间`。包含完整年月日和时分秒或时分，支持 `-`、`/`、`.` 或中文年月日分隔。日期必须合法，归一化时间为当地墙上时间，保留原始字符串。
- `wechat_export.transcripts[]` 返回 `source_entry`、`encoding`、`conversation_name`、`conversation_type`、`unparsed_preamble_lines` 和 `messages`。每份对话内 `seq` 从 1 起算，消息含 `sender`、`raw_timestamp`、`timestamp`、`kind` 和 `text`。正文保留内部段落与换行。整个消息只有 `[图片]`、`[视频]`、`[文件]`、`[链接]` 或对应英文标记时，`kind` 保留其类型。
- 消息头按语法推断，外观相同的正文行也可能被识别为消息头。首条消息之前未识别的非空行计入 `unparsed_preamble_lines`，回执同时报告 `lossy_partial_content` 和相应 `losses`。消费者应保留来源边界和原始时间。

## 准入与失败

整包最多 64 MiB，同时受 `--max-bytes` 限制。ZIP 沿用 FileForge 全目录及本地头准入，覆盖 ZIP64、加密、路径、条目数量、目录和声明展开大小检查。ZIP 内部路径使用 UTF-8 和斜杠分隔。此路由另拒绝路径别名与文件目录前缀冲突、链接和其他特殊条目。每项声明展开大小最多 64 MiB，声明压缩比最多 200:1。最多读取 32 份命名 transcript，合计展开 8 MiB、解码 UTF-8 12 MiB、10,000 条消息。序列化及结尾换行最多 16 MiB。

选中的 TXT 需要匹配声明长度和 CRC，并且至少含一条可解析消息。缺少命名条目、选中条目编码不支持或没有合法消息头均返回不支持。损坏的选中载荷或摘要不匹配返回输入错误，预算超限或档案准入失败返回拒绝，均无部分对话输出。

ZIP 媒体条目只经过目录准入，媒体载荷 CRC 未验证。操作无解压写盘、网络或微信数据库读取，普通 `document` 入口及 MCP 范围维持各自合同。
