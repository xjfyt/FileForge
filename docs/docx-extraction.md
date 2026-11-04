# DOCX 已存储正文提取契约

`extract <input> --format docx` 显式读取受限 Transitional DOCX 的**已存储正文文字**，按 XML 顺序返回段落和简单矩形表格。它不是 Word 可见文本提取、布局渲染、完整 DOCX 转换或 OOXML 验证器；扩展名不参与选择，`inspect` 的 Word 家族候选也不调用此提取器。

```sh
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract sample.docx --format docx
```

## 支持与保留语义

- 使用常规主部件 `word/document.xml`、Transitional WordprocessingML 命名空间和普通 DOCX 主部件 content type；支持受限 ZIP stored/deflated 包。
- 正文段落按顺序连接 run 中的 `w:t`；XML 实体被解码。保留解析后的空格、空段落、TAB、换行、不换行连字符 U+2011 和软连字符 U+00AD。XML 本身的规范化仍会发生，不承诺原始 XML 字节往返。
- 表格每行必须有相同数量的单元格，每格至少含一个段落。保留行、格和格内段落顺序，不凭第一行推断表头。
- 允许有限的格式声明、书签和校对标记，但不在结果中重现。字体、强调、标题级别、分页、样式继承和视觉阅读顺序均未解析。
- 辅助 styles、settings、webSettings、fontTable、theme、numbering、customXml、customXmlProps 和 stylesWithEffects 关系可被接受，但其内容不是正文输出，也不用于计算有效格式。

**存储文本不等于可见文本。** 直接 run 隐藏属性 `w:vanish` 和直接编号属性 `w:numPr` 会拒绝；然而样式引用可以被接受而不解析继承，所以经样式继承的隐藏文字仍可能被返回，基于样式生成的列表编号/项目符号可能缺失。不要把成功结果用于证明“文档中用户能看到的全部文字”或“没有隐藏内容”。

## 不支持的结构

遇到不支持的正文元素或非允许的关系，整个提取失败，不返回前面已成功解析的段落。典型拒绝项包括：

- 图片、绘图、嵌入对象、文本框、公式对象、altChunk 和内容控件。
- 修订、字段、超链接、批注、脚注/尾注、页眉/页脚。
- 直接隐藏/编号属性、页面/分栏换行、嵌套表格、合并单元格和不规则行。
- 不在有限允许列表中的格式树、Strict OOXML、宏启用主部件和 VBA 项目、外部关系。
- 加密、ZIP64、不支持的压缩/ZIP 特性、非 UTF-8/XML 1.0、DTD 和处理指令。

这不是穷举的兼容性清单；一个常见的 Word 文件也可能因格式声明超出子集而失败。外部关系不会被下载或访问。

## 报告与输出

成功报告使用 `engine=fileforge-docx-subset`、`input.detected_format=ooxml_word`、`input.evidence=bounded_transitional_docx_subset_parse`、`fidelity=body_text_only`，并附带 `docx_subset` 警告。`outputs` 仍为空，不创建输出文件。`document` 包含：

- `format`：`docx`。
- `blocks`：顺序数组，段落为 `{"kind":"paragraph","text":"..."}`；表格为 `{"kind":"table","rows":[[["格内段落 1","格内段落 2"]]]}`，即行 → 格 → 段落字符串。
- `text`：正文块之间空一行；表格行之间换行、格之间 TAB、格内段落之间换行。源文本本身也可能有 TAB/换行，不能反向拆分为无歧义表格，应使用 `blocks`。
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
| 单 XML 节点文本 / 单属性值 | 65536 UTF-8 字节 |
| 每个 XML 部件 | 100000 节点、400000 事件、深度 64、每节点 32 属性（含命名空间声明） |
| 每 XML 树保留的名称、命名空间、属性和文本 | 8 MiB，重复展开的命名空间重复计量 |
| 每份 text / markdown 表示 | 各 8 MiB |
| CLI 完整序列化输出 | 16 MiB，包含换行；非 JSON 模式包含说明文字 |

另继承 [ZIP 元数据预算](container-inspection.md#固定安全预算)。`capabilities.docx_extraction_limits` 公布输入、JSON、块数、格数和每份输出表示的主要预算；`docx_support` 声明存储文本语义、未渲染/未解析样式/未生成列表标签和整体失败策略。固定预算不能通过 CLI 调高。

输入通过既有受限句柄策略打开。包内所有部件均有界解压并校验长度/CRC；以 `.xml` 命名的部件检查 XML 语法，以 `.rels` 命名的关系部件检查关系和目标。辅助 XML 不做完整 schema/语义验证，未引用部件也不意味着其文档语义已获认可。成功不是完整 OPC/OOXML 合法性认证，更不是恶意文件扫描。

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

核心合成包测试和一个 python-docx 生成的简单文档烟测覆盖顺序、Unicode、表格、转义、空白、关系/不支持内容拒绝、CRC/XML/部分预算及整体失败；CLI 检查能力、报告、退出码和安全路径。具体见[测试指南](testing.md)。这些不是复杂 Word/WPS/LibreOffice 兼容性认证、所有预算边界穷举或 Windows 原生验证。
