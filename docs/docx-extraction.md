# DOCX 已存储正文提取契约

`extract <input> --format docx` 显式读取受限 Transitional DOCX 的**已存储正文文字**，按 XML 顺序返回段落和简单矩形表格。它不是 Word 可见文本提取、布局渲染、完整 DOCX 转换或 OOXML 验证器；扩展名不参与选择，`inspect` 的 Word 家族候选也不调用此提取器。

```sh
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract sample.docx --format docx
```

## 支持与保留语义

- 使用常规主部件 `word/document.xml`、Transitional WordprocessingML 命名空间和普通 DOCX 主部件 content type；支持受限 ZIP stored/deflated 包。
- 正文段落按顺序连接 run 中的 `w:t`；XML 实体被解码。保留解析后的空格、空段落、TAB、换行、不换行连字符 U+2011 和软连字符 U+00AD。XML 本身的规范化仍会发生，不承诺原始 XML 字节往返。
- 段落中的有限 `w:hyperlink` 可以包含普通受支持 run：链接显示文字按原顺序并入段落，目标仅保存为不执行的元数据，不生成可点击链接。
- 表格每行必须有相同数量的单元格，每格至少含一个段落。保留行、格和格内段落顺序，不凭第一行推断表头。
- 允许有限的格式声明、书签和校对标记，但不在结果中重现。字体、强调、标题级别、分页、样式继承和视觉阅读顺序均未解析。
- 辅助 styles、settings、webSettings、fontTable、theme、numbering、customXml、customXmlProps 和 stylesWithEffects 关系可被接受，但其内容不是正文输出，也不用于计算有效格式。

**存储文本不等于可见文本。** 直接 run 隐藏属性 `w:vanish` 和直接编号属性 `w:numPr` 会拒绝；然而样式引用可以被接受而不解析继承，所以经样式继承的隐藏文字仍可能被返回，基于样式生成的列表编号/项目符号可能缺失。不要把成功结果用于证明“文档中用户能看到的全部文字”或“没有隐藏内容”。

## 不支持的结构

遇到不支持的正文元素或非允许的关系，整个提取失败，不返回前面已成功解析的段落。典型拒绝项包括：

- 图片、绘图、嵌入对象、文本框、公式对象、altChunk 和内容控件。
- 修订、字段（包括 HYPERLINK 字段）、嵌套超链接、批注、脚注/尾注、页眉/页脚。
- 直接隐藏/编号属性、页面/分栏换行、嵌套表格、合并单元格和不规则行。
- 不在有限允许列表中的格式树、Strict OOXML、宏启用主部件和 VBA 项目、正文超链接以外的外部关系。
- 加密、ZIP64、不支持的压缩/ZIP 特性、非 UTF-8/XML 1.0、DTD 和处理指令。

这不是穷举的兼容性清单；一个常见的 Word 文件也可能因格式声明超出子集而失败。外部关系不会被下载或访问。

## 超链接元数据

`document.hyperlinks` 始终是数组，没有链接时为 `[]`；按正文遍历顺序列出实际 `w:hyperlink`，不是未使用关系的目录。每条包含：

- `paragraph_index`：从 0 开始的全局段落序号，包含空段落、正文段落及表格单元格内段落。表格按行、格、格内段落顺序遍历；它不是 `blocks` 索引。
- `start_byte` / `end_byte`：该段落解析后 text 内的 UTF-8 字节偏移，区间为 `[start_byte, end_byte)`。不是字符数、UTF-16 位置、整个 `document.text` 偏移或 Markdown 偏移。空链接可产生相等偏移；Unicode、多 run、TAB/换行均按实际段落字节计量。
- `relationship_id`：`r:id`，无关系引用时为 null。引用必须存在且类型为 hyperlink。
- `target`：关系中的解码后原始 Target 字符串；无关系引用时为 null。不会拼接 anchor、改写 URL 或转换为绝对链接。
- `target_mode`：`External` 或 `Internal`（未声明时默认为 Internal）；纯 anchor 链接为 null。
- `anchor`：独立的 `w:anchor` 字符串，未提供时为 null；不验证书签是否存在，不解析目标位置。

链接必须至少有非空 `r:id` 或非空 `w:anchor`，也可以两者都有。内部关系按包内路径规则解析并检查目标部件存在，但报告保留原 Target；外部 hyperlink 仅在主正文关系文件中被接受。允许合法布尔值的 `w:history`，但不在报告中重现；tooltip、target frame、docLocation 等其他属性超出此子集，整体拒绝。

**目标是未信任的惰性元数据，不是经过安全检查的 URL。** 不检查协议是否安全或目标是否可信；包括危险 scheme 的字符串也可能被保存。提取器不访问网络、不跟随目标，不把 target/anchor 插入 Markdown 链接或 HTML href。调用方若要显示成可点击链接，必须自行实施协议与目的地策略，不能把成功提取视作访问授权。

**输出可能含敏感数据。** Target 可以包含查询参数、凭据、令牌或其他秘密，提取器不脱敏。JSON 和非 JSON 模式都会输出完整元数据；分享报告、日志或提交测试产物前应检查这些内容。Markdown 只包含显示文字，不包含链接目标，但显示文字本身仍可能敏感。

## 报告与输出

成功报告使用 `engine=fileforge-docx-subset`、`input.detected_format=ooxml_word`、`input.evidence=bounded_transitional_docx_subset_parse`、`fidelity=body_text_only`，并附带 `docx_subset` 警告。`outputs` 仍为空，不创建输出文件。`document` 包含：

- `format`：`docx`。
- `blocks`：顺序数组，段落为 `{"kind":"paragraph","text":"..."}`；表格为 `{"kind":"table","rows":[[["格内段落 1","格内段落 2"]]]}`，即行 → 格 → 段落字符串。
- `text`：正文块之间空一行；表格行之间换行、格之间 TAB、格内段落之间换行。源文本本身也可能有 TAB/换行，不能反向拆分为无歧义表格，应使用 `blocks`。
- `hyperlinks`：上述独立元数据数组；链接显示文字仍在 `blocks/text/markdown` 中，Markdown 不生成实时链接。
- `markdown`：正文段落转义 ASCII 标点和 HTML 特殊字符，换行输出 Markdown 硬换行；表格使用 HTML `<table>/<tr>/<td>/<p>`，不生成 `<th>`。不重现格式或标题语义。

Markdown 不是严格的显示保真格式：空段落、连续空格、TAB 和前导缩进在渲染器中可能折叠、归一化或被解释为代码块；HTML 表格还取决于渲染器是否允许 HTML。需要解析后的源文本字符时使用 `blocks` 或 `text`，不要从渲染后的 Markdown 还原。

`--json` 返回完整报告。非 JSON 模式先给出子集限制说明，再输出同一 JSON 报告，并不是纯文本或独立 Markdown 导出。尚无 `--to md|text` 或 `--out` 工作流。

## 预算与安全边界

| 项目 | 上限 |
| --- | --- |
| 输入 | `min(--max-bytes, 4 MiB)`；最多额外读取 1 字节检测增长 |
| 单条目 / 全包实际解压量 | 8 MiB / 32 MiB，包括不输出的部件 |
| 正文顶层块数 | 10000 |
| 全部段落数（含表格内） | 10000 |
| 全部表格单元格数 | 10000 |
| 全包关系条目数 | 4096，包含根关系和辅助关系，不只计超链接 |
| 全包关系元数据字节 | 1 MiB，累计 Id、Type、保留的 Target 与 TargetMode 的 UTF-8 字节 |
| 正文超链接条目数 | 10000，含空显示文字的链接 |
| 输出超链接元数据字节 | 独立的 1 MiB，累计 relationship_id、target、target_mode、anchor；重复引用重复计量 |
| 单 XML 节点文本 / 单属性值 | 65536 UTF-8 字节 |
| 每个 XML 部件 | 100000 节点、400000 事件、深度 64、每节点 32 属性（含命名空间声明） |
| 每 XML 树保留的名称、命名空间、属性和文本 | 8 MiB，重复展开的命名空间重复计量 |
| 每份 text / markdown 表示 | 各 8 MiB |
| CLI 完整序列化输出 | 16 MiB，包含换行；非 JSON 模式包含说明文字 |

另继承 [ZIP 元数据预算](container-inspection.md#固定安全预算)。`capabilities.docx_extraction_limits` 公布输入、JSON、块数、格数、每份输出表示及关系/链接元数据的主要预算；`docx_support` 声明存储文本语义、未渲染/未解析样式/未生成列表标签和整体失败策略，并在 `hyperlinks` 中声明段落/字节索引、只支持主文档链接、不访问/不验证 URL 安全/不生成实时链接及不解析 anchor。关系字符串与输出链接字符串各有独立的 1 MiB 预算。固定预算不能通过 CLI 调高。

输入通过既有受限句柄策略打开。包内所有部件均有界解压并校验长度/CRC；以 `.xml` 命名的部件检查 XML 语法，以 `.rels` 命名的关系部件检查关系，内部目标检查包内存在性，外部超链接只保留字符串。辅助 XML 不做完整 schema/语义验证，未引用部件也不意味着其文档语义已获认可。成功不是完整 OPC/OOXML 合法性认证，更不是恶意文件扫描。

处理在主进程内，未提供隔离 worker、CPU/RSS 硬限制、超时、取消或不可变输入快照。预算不等同于任意恶意 Office 文件的生产隔离保障。

## 失败与验证

- `invalid_docx` / 退出 2：畸形或歧义结构，例如 CRC/长度错误、缺失关系目标或重复关键元素。
- `unsupported_docx` / 退出 3：超出受支持 DOCX/XML 子集。
- `security_rejected` / 退出 4：路径、ZIP 元数据策略或预算拒绝。
- I/O / 退出 1：打开或读取失败。

普通失败报告为 `status=failed`、`document=null`。CLI 序列化超限使用顶层错误信封，不带 document。整个输出先准备再写 stdout，但 stdout 写入并非原子事务，写失败仍可能截断；核心 API 调用方负责自己的序列化预算。

```sh
cargo test --locked -p fileforge-core docx
cargo test --locked -p fileforge-cli --test docx
```

核心合成包测试和 python-docx 生成的简单文档/超链接烟测覆盖顺序、Unicode、表格、转义、空白、关系/不支持内容拒绝、CRC/XML/部分预算及整体失败。链接测试覆盖 Unicode 字节偏移、表格段落索引、惰性目标/未解析 anchor、非法引用、嵌套内容和关系/链接元数据预算；CLI 检查能力、报告、退出码和安全路径。具体见[测试指南](testing.md)。这些不是复杂 Word/WPS/LibreOffice 兼容性认证、所有预算边界穷举或 Windows 原生验证。
