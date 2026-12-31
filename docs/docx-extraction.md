# DOCX 已存储正文提取契约

`document-outline` 和 `document-blocks` 面向需要先定位再读取的 Agent。前者按显式大纲级别和有限段落样式继承列出标题，后者按一基正文区块读取段落或表格。两者输出 JSON，返回 `next_block` 和同一次读入的 `input.sha256`。继续读取时用 `--start-block` 和 `--expect-sha256` 绑定原件。缓存页数若存在会标明 `basis=cached_producer`、`freshness=unknown`。实际视觉页使用指定 Office 引擎导出的 PDF。

```sh
fileforge --root /input document-outline contract.docx --max-entries 20
fileforge --root /input document-blocks contract.docx --start-block 10 --max-blocks 8 --expect-sha256 <source-sha256>
```

`--max-entries` 默认 32、最大 128，标题文本最多 256 个字符。区块窗口默认 16 块及 16 KiB 区块 JSON，最大分别为 64 块及 64 KiB。范围控制返回内容，命令仍验证 DOCX 包与正文结构。块坐标依赖同一原件内容，哈希不匹配时返回 `document_source_changed`。

## 校验来源后读取正文

```sh
fileforge --root /input --json document contract.docx --docx-body
fileforge --root /input --json document contract.docx --docx-body \
  --no-sections --expect-sha256 <source-sha256>
```

`--docx-body` 显式使用 DOCX 正文读取器和统一 `document` 回执。读取器打开一次准入文件，为将要解析的同一份有界字节计算 SHA-256。若给定 `--expect-sha256`，先验证摘要格式，再打开文件，读取后在 ZIP 识别及解码前校验摘要。摘要接受大小写十六进制的 64 位字符串。格式错误返回 `invalid_arguments`，失配返回 `document_source_changed`，均为退出码 2，均无正文。正常的包检查与预算仍生效。

成功回执的 `input.sha256` 是小写摘要，`input.size_bytes` 与 `input.bytes_hashed` 都是已解析源字节长度。正文范围由 `format=docx`、`source=stored_body_text`、`engine=fileforge-docx-subset` 标识。普通正文的 `fidelity` 为 `body_text_only`，有兼容省略时为 `lossy_partial_content` 并保留 `losses`。正文以 `text` 返回，`sections` 含一个同文本的 `Body` 节，包括空正文。传 `--no-sections` 时节列表为空。用同一摘要可调用 `document-outline` 或 `document-blocks` 检验后续读取的原件。

本选项的 `docx_subset` 常规提示只说明正文范围。段落和简单表格按 XML 顺序返回，单元格之间用制表符分隔，显式分页或分栏符记为换行。正文可能包含隐藏文本，不含页眉页脚和生成的列表编号，不提供版式或可见性保证。链接仅保留标签，不访问目标。核对原件使用 `input.sha256`，核对实际缺失和风险使用 `losses`、`warnings`、`diagnostics`。普通 `document` 和富文本提取保留各自的说明。

本选项需要全局 `--json`，可与 `--no-sections` 组合。PDF 选页及 PPTX 备注选项使用各自的模式。直接调用 `document` 时继续自动识别格式。

### 选择正文修订视图

只有 `--json document INPUT --docx-body` 可以指定 `--revision-view`。先检查 `capabilities.document.docx_body.revision_view.values`。省略此选项时，正文读取器仍拒绝含段内插入或删除的文档。指定视图只读取正文，不会接受、拒绝或写回原件中的任何修订。

```sh
fileforge --root /input --json document contract.docx --docx-body --revision-view accepted
# 将第一次成功回执的 input.sha256 赋给 SOURCE_SHA256 后，再读取同一版本。
fileforge --root /input --json document contract.docx --docx-body \
  --revision-view rejected --no-sections --expect-sha256 "$SOURCE_SHA256"
```

两种视图都保留未修订的正文。`accepted` 保留段内 `w:ins` 的新增文本，排除 `w:del` 的删除文本。`rejected` 保留 `w:del` 中的 `w:delText`，排除新增文本。例如“交付”后删除“周一”、插入“周三”，两次分别得到“交付周三”和“交付周一”。

修订元素须为正文段落的直接子元素，具有数字 `w:id`，可带 `w:author` 和 `w:date`。每个修订元素还可带一个[微软规范定义的 `w16du:dateUtc`](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-docx/d760867e-6bc3-43c7-ac53-b32247e1b7e6)，按命名空间 URI 和属性名识别，仅作为 UTC 时间元数据，不影响正文取舍。只接收含文字的 `w:r` 及受支持的 `w:rPr` 属性。纯插入或纯删除的段落在某个视图下可能为空。缺失编号、空修订、错误的子元素和复杂修订（如嵌套、移动）即使出现在将被排除的内容中也会导致读取失败，`strict` 和 `lossy` 均不返回部分正文。

成功回执新增顶层字符串 `revision_view`，值与请求一致，`notices` 中包含 `docx_revision_view`。`text` 和可选的 `Body` 节均对应所选视图。`input.sha256` 仍标识完整原件，不同视图的正文缓存应分别保存。默认读取和失败回执均省略 `revision_view`。仍需检查兼容性损失和诊断。

修订视图在 `lossy` 模式下可省略文档根部仅声明 `w:background` 颜色的 `mc:AlternateContent`，省略写入 `losses`。`strict` 仍拒绝该包装。任一分支若含正文、修订或关系引用，读取失败。[Word 2010 冲突修订和冲突范围标记](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.office2010.word?view=openxml-3.0.1)在兼容处理前即被拒绝。

### 正文和结构提取的通用限制

CLI 默认使用 OOXML `lossy` 兼容策略；库的 `Policy::new()` 默认 `strict`。下文未特别注明的 4 MiB 输入、8 MiB 单部件和 32 MiB 解压预算描述严格模式；兼容模式分别为 64 MiB、32 MiB、128 MiB，仍受 `--max-bytes` 和 XML/文本/结构预算限制。实际发生兼容省略时，所有表示与图片导出保留 `lossy_partial_content` 和逐项 `losses`。常规范围说明在 `notices`，实际风险仍在 `warnings`。参见[兼容策略](ooxml-compatibility.md)与[诊断分类](integration-contract.md#诊断分类与消费方迁移)。

`extract <input> --format docx` 显式读取受限 Transitional DOCX 的**已存储正文文字**，按 XML 顺序返回段落和简单矩形表格。它不是 Word 可见文本提取、布局渲染、完整 DOCX 转换或 OOXML 验证器；扩展名不参与选择，`inspect` 的 Word 家族候选也不调用此提取器。

**准入策略**：CLI 默认 `--ooxml-compatibility lossy`，可省略不含正文的扩展/元数据（`w:pPr/w:rPr`、`extLst`、`tblPrEx` 等），并把 VML/DrawingML 文本框文字线性化为 `w:t`；所有省略写入 `report.losses` 并降级 `fidelity=lossy_partial_content`。含正文的未知结构仍整体失败。`--ooxml-compatibility strict` 保持本文其余部分描述的历史严格子集。另默认排除 `~$` 等临时/锁文件。完整契约见 [OOXML 兼容策略](ooxml-compatibility.md)。

**结构性文本检查收紧。** 本格式原有结构检查位置只允许 XML 空白（空格、TAB、CR、LF），裸 NBSP、U+2028 等非 XML 空白，包括实体/CDATA 写法，返回 `invalid_docx`，不再静默丢弃。此范围包括已检查的正文、已启用的页眉页脚、表格、受支持声明和关系容器；未选内容也在原有完整输入检查范围内。这是对旧版错误接纳输入的兼容性收紧，旧版成功不证明结构有效。实际 `w:t` 文字与属性值仍按原规则保留，XML 空白仍可用于格式化。既有子元素白名单、预算和其他格式的行为不变；原先仅做 XML 解析的辅助部件不会因此新增语义检查，也不构成完整 schema 验证。

```sh
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract sample.docx --format docx
```

<a id="支持与保留语义"></a>

## 一、支持与保留语义

- 使用常规主部件 `word/document.xml`、Transitional WordprocessingML 命名空间和普通 DOCX 主部件 content type；支持受限 ZIP stored/deflated 包。
- 正文段落按顺序连接 run 中的 `w:t`；XML 实体被解码。保留解析后的空格、空段落、TAB、换行、不换行连字符 U+2011 和软连字符 U+00AD。XML 本身的规范化仍会发生，不承诺原始 XML 字节往返。
- 段落中的有限 `w:hyperlink` 可以包含普通受支持 run：链接显示文字按原顺序并入段落，目标仅保存为不执行的元数据，不生成可点击链接。
- 默认表格每行必须有相同数量的单元格，每格至少含一个段落。保留行、格和格内段落顺序，不凭第一行推断表头。合并格可在[完整正文报告](#显式合并单元格子集)及 [DOCX → HTML 转换或核验](#html-显式合并单元格子集)中显式启用。
- 允许有限的格式声明、书签和校对标记，但不在结果中重现。字体、强调、标题级别、分页、样式继承和视觉阅读顺序均未解析。
- 辅助 styles、settings、webSettings、fontTable、theme、numbering、customXml、customXmlProps 和 stylesWithEffects 关系可被接受。主 styles/numbering 的选定声明作为独立元数据保留，其余辅助内容不作为正文输出；均不用于计算有效格式。

**存储文本不等于可见文本。** 直接 run 隐藏属性 `w:vanish` 会拒绝；有限 `w:numPr` 现在作为直接声明保存，不生成标签；然而样式引用可以被接受而不解析继承，所以经样式继承的隐藏文字仍可能被返回，基于样式生成的列表编号/项目符号可能缺失。不要把成功结果用于证明“文档中用户能看到的全部文字”或“没有隐藏内容”。

<a id="不支持的结构"></a>

## 二、不支持的结构

遇到不支持的正文元素或非允许的关系，整个提取失败，不返回前面已成功解析的段落。典型拒绝项包括：

- 图片、绘图、嵌入对象、文本框、公式对象、altChunk 和内容控件。
- 修订（仅上述正文修订视图允许段内简单插入和删除）、字段（包括 HYPERLINK 字段）、嵌套超链接、批注、脚注/尾注；默认也拒绝页眉/页脚，显式可选子集见下节。
- 直接隐藏属性、超出子集的编号/编号修订、未知换行类型、嵌套表格和不规则行；合并单元格默认拒绝，只有下述显式正文子集例外。
- 不在有限允许列表中的格式树、Strict OOXML、宏启用主部件和 VBA 项目、正文超链接以外的外部关系。
- 加密、ZIP64、不支持的压缩/ZIP 特性、非 UTF-8/XML 1.0、DTD 和处理指令。

这不是穷举的兼容性清单；一个常见的 Word 文件也可能因格式声明超出子集而失败。外部关系不会被下载或访问。

<a id="超链接元数据"></a>

## 三、超链接元数据

正文 `document.hyperlinks` 始终是数组，没有链接时为 `[]`；按正文遍历顺序列出实际 `w:hyperlink`，不是未使用关系的目录。每条包含：

- `paragraph_index`：从 0 开始的全局段落序号，包含空段落、正文段落及表格单元格内段落。表格按行、格、格内段落顺序遍历；它不是 `blocks` 索引。
- `start_byte` / `end_byte`：该段落解析后 text 内的 UTF-8 字节偏移，区间为 `[start_byte, end_byte)`。不是字符数、UTF-16 位置、整个 `document.text` 偏移或 Markdown 偏移。空链接可产生相等偏移；Unicode、多 run、TAB/换行均按实际段落字节计量。
- `relationship_id`：`r:id`，无关系引用时为 null。引用必须存在且类型为 hyperlink。
- `target`：关系中的解码后原始 Target 字符串；无关系引用时为 null。不会拼接 anchor、改写 URL 或转换为绝对链接。
- `target_mode`：`External` 或 `Internal`（未声明时默认为 Internal）；纯 anchor 链接为 null。
- `anchor`：独立的 `w:anchor` 字符串，未提供时为 null；不验证书签是否存在，不解析目标位置。

链接必须至少有非空 `r:id` 或非空 `w:anchor`，也可以两者都有。内部关系按包内路径规则解析并检查目标部件存在，但报告保留原 Target；外部 hyperlink 仅在主正文关系文件中被接受。允许合法布尔值的 `w:history`，但不在报告中重现；tooltip、target frame、docLocation 等其他属性超出此子集，整体拒绝。

**目标是未信任的惰性元数据，不是经过安全检查的 URL。** 不检查协议是否安全或目标是否可信；包括危险 scheme 的字符串也可能被保存。提取器不访问网络、不跟随目标，不把 target/anchor 插入 Markdown 链接或 HTML href。调用方若要显示成可点击链接，必须自行实施协议与目的地策略，不能把成功提取视作访问授权。

**输出可能含敏感数据。** Target 可以包含查询参数、凭据、令牌或其他秘密，提取器不脱敏。JSON 和非 JSON 模式都会输出完整元数据；分享报告、日志或提交测试产物前应检查这些内容。Markdown 只包含显示文字，不包含链接目标，但显示文字本身仍可能敏感。

<a id="编号与主样式声明元数据"></a>

## 四、编号与主样式声明元数据

`document.numbering` 始终存在，`interpretation` 为 `declared_only_labels_and_effective_styles_unresolved`。这是声明目录，不是有效列表结构或标签生成器；即使直接 `numPr` 被接受，`text` 和 `markdown` 也不添加编号/项目符号，不运行计数器、重启逻辑或样式继承。

字段如下，所有 Option 缺失值序列化为 null，集合为空时为 `[]`：

- `source_part` / `styles_source_part`：从主文档关系定位的 numbering 和主 styles 包内路径；没有该关系则为 null。关系须唯一且匹配对应 content type，不通过固定文件名猜测，不读取 stylesWithEffects 作为替代主样式。
- `abstract_numbers`：每项含 `id`、可空的 `multi_level_type`、`style_link`、`numbering_style_link` 和 `levels`。每层含 `level`（0–8）、可空 `start`（有符号 32 位）、`format`、`text`、`restart`（0–9）、`suffix`、`paragraph_style`、`legal_numbering`。`text` 是原 `lvlText` 模板，例如 `%1.`，不是已生成的标签。
- `instances`：每项含非零 `id`、`abstract_id` 和 `overrides`。覆盖项含 `level`、可空 `start_override`、可空 `definition`（与上述层定义同形状）；至少有一种覆盖，层定义必须与覆盖层号相符。
- `style_declarations`：主 styles 中各个 style 的 `id`、可空 `style_type`、`is_default`、`based_on` 和 `numbering`。后者只保留该样式直接 `pPr/numPr` 下的 `number_id`、`level`，不合并父样式。
- `document_defaults`：只保留主 styles 的 `docDefaults/pPrDefault/pPr/numPr` 声明；没有该节点则为 null。
- `paragraphs`：仅有直接 `pPr/numPr` 的段落，包含 `paragraph_index`、`number_id`、`level`，后两项可分别为 null。编号索引与超链接相同，0 起算并包含空段落、表格内段落。
- `paragraph_styles`：仅有直接 `pStyle` 的段落，含同一 `paragraph_index`、`style_id`、`primary_style_exists`。最后一项只说明主 styles 是否有该 ID；缺失样式可保留为 false，不等于确定没有样式效果。

**缺失与清除不同。** `number_id=null` 或 `level=null` 表示该节点没有声明，不能解释为“不编号”或默认层 0；空 `numPr` 保留两个 null。`number_id=0` 是显式的编号抑制声明，保留 0，不查找实例，但也不据此计算最终显示。缺失的 start/format/text 等层属性保持 null，不合成规范默认值。`document_defaults=null` 与存在但为空的声明对象不同。

主样式的 basedOn 缺失目标、循环和超过预算的链会拒绝，但验证引用不等于求解继承。编号实例必须引用已有 abstract；非零直接 numId 必须存在。明确 level 需匹配 abstract/覆盖层，存在 numStyleLink 时允许继续保持未解析。编号 styleLink、numStyleLink 和层 pStyle 引用需在主 styles 中存在，但不求解其效果。

支持的 numFmt 声明仅为 `decimal`、`upperRoman`、`lowerRoman`、`upperLetter`、`lowerLetter`、`decimalZero`、`bullet`、`none`；允许的 suffix 为 `tab`、`space`、`nothing`。多级类型只允许 `singleLevel`、`multilevel`、`hybridMultilevel`。它们的名称被保留，不表示已实现各自渲染。图片项目符号、未知编号格式、numFmt 自定义 format 属性、lvlText null 属性、编号修订和其他不支持的编号结构整体拒绝。

仅提取选定主样式声明，不完整验证样式 schema，不解析条件/表格样式、默认样式应用、样式链接、字体/项目符号字形或 stylesWithEffects；也不重现编号对齐、缩进、制表和 run 格式。因此不能由这些元数据直接宣称恢复了 Word 的有效编号或可见标签。

<a id="报告与输出"></a>

## 五、报告与输出

默认成功报告使用 `engine=fileforge-docx-subset`、`input.detected_format=ooxml_word`、`input.evidence=bounded_transitional_docx_subset_parse`、`fidelity=body_text_only`，并附带 `docx_subset` 能力说明（`notices`）。未选择 `--to` 时 `outputs` 为空，不创建输出文件，`document` 包含：

- `format`：`docx`。
- `blocks`：顺序数组，段落为 `{"kind":"paragraph","text":"..."}`；表格为 `{"kind":"table","rows":[[["格内段落 1","格内段落 2"]]]}`，即行 → 格 → 段落字符串。
- `text`：正文块之间空一行；表格行之间换行、格之间 TAB、格内段落之间换行。源文本本身也可能有 TAB/换行，不能反向拆分为无歧义表格，应使用 `blocks`。
- `layout_breaks`：显式分页/分栏符来源元数据，详见下节；缺失时为 `[]`，不是实际页面列表。
- `numbering`：上述编号和主样式声明元数据，不改变正文或生成列表标签。
- `hyperlinks`：上述独立元数据数组；链接显示文字仍在 `blocks/text/markdown` 中，Markdown 不生成实时链接。
- `markdown`：正文段落转义 ASCII 标点和 HTML 特殊字符，换行输出 Markdown 硬换行；表格使用 HTML `<table>/<tr>/<td>/<p>`，不生成 `<th>`。不重现格式或标题语义。

Markdown 不是严格的显示保真格式：空段落、连续空格、TAB 和前导缩进在渲染器中可能折叠、归一化或被解释为代码块；HTML 表格还取决于渲染器是否允许 HTML。需要解析后的源文本字符时使用 `blocks` 或 `text`，不要从渲染后的 Markdown 还原。

未选择 `--to` 时，`--json` 返回完整报告，非 JSON 模式先给出子集限制说明再输出同一 JSON 报告。显式选择下面的输出表示可导出原有 text 或 markdown 字段；不扩展解析子集。

<a id="预算与安全边界"></a>

### 1、显式 text / md 输出

```sh
cargo run --locked -p fileforge-cli -- --root /path/to/files extract sample.docx --format docx --to text
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract sample.docx --format docx --to md
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract sample.docx --format docx --to text --output-root /path/to/output --output body.txt
```

`--to` 只接受 DOCX 的 text/md；JSON 仍由全局 `--json` 控制。文件输出必须同时给出 `--output-root`、`--output` 和 `--to`，根目录须已存在，文件名为单一叶名称。不提供 `--out` 别名，不按扩展名选择格式。完整源包仍先通过原有 ZIP、XML、关系和元数据检查，再只生成选定的正文表示。选择 text 不再生成未请求的 Markdown，也不受其转义后大小限制；选择 md 同样不另建纯文本表示。未指定 --to 的完整提取仍生成 text 和 markdown，两份表示各自受原预算限制。

- **raw stdout：** 精确写出选中的 UTF-8 字符串，不附加换行、BOM 或 JSON 包装。限制警告到 stderr；写出并 flush 后，stderr 输出 `Output SHA-256: ...`。失败不输出部分解析结果，stdout I/O 错误仍可能截断。丢弃 stderr 会丢失警告和摘要。
- **JSON stdout：** 普通报告加 `output_format=text|md`，内容在顶层 `text` 或 `markdown`。没有完整 document/blocks/hyperlinks/numbering。成功带 `output_sha256`；普通失败内容 null、无摘要，序列化超限为顶层错误信封。
- **文件模式：** 文件只有相同精确内容，stdout 仅给元数据完成报告（JSON 或人类可读），不再复制正文。复用[实验性不覆盖输出](atomic-output.md)的平台、文件系统与目录权限约束；已有目标不覆盖，解析失败不发布。JSON `conversion` 是复用回执字段，含 format、representation 和 rendering_performed=false，不表示 Word 渲染。

摘要覆盖选定表示的原始 UTF-8 字节，不含警告、JSON 转义/包装/最终换行或回执。文件确认发布时为 `publication.sha256`，raw 为 stderr 摘要，JSON stdout 为 `output_sha256`。摘要不是源文件哈希、来源认证、完整提取证明或持久性保证；空输出可有标准空字节摘要。

文件已发布但目录持久性未确认时为 `published_not_durable`、退出 1，仍有已发布字节和摘要；`publication_unknown` 的发布状态/字节数为 null、无摘要，不能盲目重试或删除。Windows/macOS 确认发布仍遵循未确认目录持久性合同。完整语义见输出契约，不把非零退出一概理解为“没有文件”。

**格式受限导出，不是 Word 排版转换。** 仍可能包含继承的隐藏文字，缺少生成的列表标签；分页、表头语义和可见性不恢复。Markdown 使用转义文字/HTML 表格，空白渲染可能变化。选定表示省略结构块、超链接 target/anchor、编号/主样式声明和 layout_breaks 来源目录，`docx_selected_representation` 能力说明（`notices`）明确此限制；需要这些信息时不使用 `--to`。显示文字自身仍可能敏感，省略元数据不等于脱敏。

选定的 text 或 markdown 内容最多 8 MiB，JSON/文件完成报告最多 16 MiB（含最终换行）。JSON 转义膨胀可先触发报告上限；文件报告不再嵌入正文，但在发布前仍做报告预算检查。完整源包的输入、解压、XML、结构和元数据预算不变；未生成的另一正文表示不计输出预算。`formats.docx_output_targets` 列出 text/md，命令仍是 extract，不将其列为通用 convert 路线。

## 六、预算与安全边界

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
| abstract 编号定义 / 编号实例 / 主样式声明 | 各 1024 条，独立计数 |
| 每 abstract 层 / 每实例层覆盖 | 各最多 9 个不同层号（0–8） |
| 编号/样式保留字符串总量 | 独立的 1 MiB，含来源路径、选定声明字符串和重复段落 style_id |
| basedOn 链 | 最多 64 次基础样式跳转 |
| 段落直接编号 / 段落样式引用 | 各最多 10000 项，并受全局段落预算限制 |
| 单 XML 节点文本 / 单属性值 | 65536 UTF-8 字节 |
| 每个 XML 部件 | 100000 节点、400000 事件、深度 64、每节点 32 属性（含命名空间声明） |
| 每 XML 树保留的名称、命名空间、属性和文本 | 8 MiB，重复展开的命名空间重复计量 |
| text / markdown 表示 | 完整提取各 8 MiB；--to 仅生成选定表示并限制为 8 MiB |
| CLI 完整序列化输出 | 16 MiB，包含换行；非 JSON 模式包含说明文字 |

另继承 [ZIP 元数据预算](container-inspection.md#二固定安全预算)。`capabilities.docx_extraction_limits` 公布输入、JSON、块数、格数、每份输出表示及关系/链接元数据的主要预算；`docx_support` 声明存储文本语义、未渲染/未解析样式/未生成列表标签和整体失败策略，并在 `hyperlinks` 中声明段落/字节索引、只支持主文档链接、不访问/不验证 URL 安全/不生成实时链接及不解析 anchor。`docx_support.numbering` 另外声明仅有直接段落/主样式元数据、不计算有效样式/计数器/标签，以及全局段落索引；`max_numbering_definitions_per_collection=1024` 和 `max_numbering_metadata_bytes=1048576` 公布编号预算。关系字符串、输出链接字符串和编号保留字符串各有独立的 1 MiB 预算。固定预算不能通过 CLI 调高。

输入通过既有受限句柄策略打开。包内所有部件均有界解压并校验长度/CRC；以 `.xml` 命名的部件检查 XML 语法，以 `.rels` 命名的关系部件检查关系，内部目标检查包内存在性，外部超链接只保留字符串。辅助 XML 不做完整 schema/语义验证，未引用部件也不意味着其文档语义已获认可。成功不是完整 OPC/OOXML 合法性认证，更不是恶意文件扫描。

处理在主进程内，未提供隔离 worker、CPU/RSS 硬限制、超时、取消或不可变输入快照。预算不等同于任意恶意 Office 文件的生产隔离保障。

<a id="失败与验证"></a>

## 七、失败与验证

- `invalid_docx` / 退出 2：畸形或歧义结构，例如 CRC/长度错误、缺失关系目标或重复关键元素。
- `unsupported_docx` / 退出 3：超出受支持 DOCX/XML 子集。
- `security_rejected` / 退出 4：路径、ZIP 元数据策略或预算拒绝。
- I/O / 退出 1：打开或读取失败。

普通失败报告为 `status=failed`、`document=null`。CLI 序列化超限使用顶层错误信封，不带 document。整个输出先准备再写 stdout，但 stdout 写入并非原子事务，写失败仍可能截断；核心 API 调用方负责自己的序列化预算。

```sh
cargo test --locked -p fileforge-core docx
cargo test --locked -p fileforge-cli --test docx
```

核心合成包测试和 python-docx 生成的简单文档/超链接烟测覆盖顺序、Unicode、表格、转义、空白、关系/不支持内容拒绝、CRC/XML/部分预算及整体失败。编号测试另覆盖直接声明、默认/覆盖、null 与 numId=0、引用错误、basedOn 深度/循环、条数和字符串预算，并含 python-docx 列表烟测；不代表标签渲染已验证。链接测试覆盖 Unicode 字节偏移、表格段落索引、惰性目标/未解析 anchor、非法引用、嵌套内容和关系/链接元数据预算；CLI 检查能力、报告、退出码和安全路径。具体见[测试指南](testing.md)。这些不是复杂 Word/WPS/LibreOffice 兼容性认证、所有预算边界穷举或 Windows 原生验证。


## 显式分页与分栏符

`w:br w:type="page"` 和 `w:br w:type="column"` 现在可在受支持 run 中提取，包括正文、表格单元格和有限超链接内。每个符号在段落 text 中替换为一个 LF，连续符号不去重；Markdown 使用既有换行转义。**这是有损的文本表示，不计算页面、页码、列位置或版面**，不能从 LF 重建分页。

`document.layout_breaks` 按正文遍历顺序记录 `paragraph_index`、`byte_offset` 和 `kind`（`page`/`column`）。段落序号从 0 开始，包含空段落和表格单元格内段落；偏移是该段落解析后 UTF-8 text 中替换 LF 所在的字节位置，不是字符数、全局 text 或 Markdown 偏移。普通 `w:br`、`type="textWrapping"` 和 `w:cr` 仍为 LF，不列入此数组。

全篇至多 10,000 个显式分页/分栏符，达到上限可成功，超过上限整体失败且不返回部分文档；其余 ZIP/XML、文本、JSON 和发布预算不变。未知 break 类型、未知属性、嵌套内容和非法 clear 值拒绝；分页/分栏的 `clear` 仅支持缺失或 `none`。textWrapping 的 `none/left/right/all` 可被接受，但不计算绕排。段落 `pageBreakBefore`、节属性、样式继承及渲染器自动换页不在此来源目录内。

新增 JSON 字段是加法变化，旧的已支持文本内容保持不变；此前被静默忽略的非法/未知 break 属性现在严格拒绝。Rust `Document` 新增公开字段，外部使用结构字面量的调用方需相应更新。


## 带边框和内边距的表格

支持正文简单矩形表格中 `tblPr/tblBorders`、`tblPr/tblCellMar`、`tcPr/tcBorders`、`tcPr/tcMar` 的有限格式声明，使带常见边框/内边距的表格能够继续提取文字。**这些格式被有损忽略**，不会把边框、颜色、粗细、内边距或主题解析为 Markdown/CSS；成功报告的 `docx_subset` 能力说明（`notices`）明确说明不重现它们。格内文字、结构块及现有 Markdown HTML 表格表示保持不变，不推断表头、合并关系或视觉布局。

- 每个容器至多一次，无属性；每个边的节点至多一次，必须为空叶节点，不允许嵌套内容。支持 top/left/bottom/right/start/end；边框还支持 insideH/insideV；仅单元格边框允许 tl2br/tr2bl。
- 边框必须有 w:val，限定为 nil、none、single、thick、double、dotted、dashed、dotDash、dotDotDash、triple、wave、doubleWave、dashSmallGap、dashDotStroked、threeDEmboss、threeDEngrave、outset、inset。其他样式拒绝。
- 可选 w:sz 接纳 0–96 整数、w:space 接纳 0–31 整数；这是安全提取的字面值接纳范围，不保证线框宽度符合 OOXML 有效值或消费软件的解释（例如 0/1 不据此认定为有效线框宽度），不计算钳制、默认值或显示粗细；w:color 为 auto 或六位十六进制；shadow/frame 为常用 OOXML 布尔值。允许有限 themeColor 名称（dark/light 1–2、accent1–6、hyperlink、followedHyperlink、background/text 1–2、none）及两位十六进制 themeTint/themeShade，但不求解主题或绘制效果。
- 内边距必须显式 w:type=dxa、w:w 为 0–31680 非负十进制整数；百分比、负数、缺失属性和其他单位不支持。以上是实现支持范围，不是所有合法 OOXML 格式的完整清单。

未知节点/属性、重复容器/边、非空内容、越界数值和无效字面值整体失败。全篇既有 ZIP/XML 深度/节点/输入预算、块/段落/单元格预算及输出预算不变，格式节点也计入 XML 限额。其他格式属性沿用原子集，不构成全 schema 验证；此格式兼容功能本身不启用合并单元格，合并格仍须单独显式选择下述子集。嵌套表格、修订、内容控件等原有拒绝策略不变。成功不表示还原了 Word 表格的视觉样式。

## 直接段落自定义制表位声明

正文、简单表格及已启用页眉/页脚中的直接 `pPr/tabs/tab` 声明现可作为有限格式接纳。这是兼容性扩展，不是 Word 对齐或可见文字渲染；原先仅因为此格式声明失败的文件可以成功，但不会生成点线等前导字符。实际 run 中的 `w:tab` 仍输出一个 U+0009，原有文字、段落/单元格次序与空白不变。JSON、text、Markdown 和 HTML 均不保存或应用制表位目录；浏览器/终端的 TAB 显示位置可能不同，不能从输出推断源对齐。成功警告明确此视觉信息丢失。

- 只允许一个无属性的 `w:tabs`，必须含至少一个无子节点的 `w:tab`。容器和叶节点只允许 XML 空白，不允许被丢弃的其他文字。
- 每个声明必须有 `w:val`、`w:pos`，可有 `w:leader`，其他属性、关系属性、命名空间伪装、扩展和嵌套内容均拒绝。`val` 仅为 `clear/left/start/center/right/end/decimal/bar/num`；leader 仅为 `none/dot/hyphen/underscore/heavy/middleDot`，缺省也可接受。旧式 `list` 仍不支持。
- `pos` 只接受可选负号加十进制数字，限定 -31680–31680 twips。这是 [Word 实现范围](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/c52e929c-fa38-4f88-9ee7-f6ec4b1ab882)，不是对完整 XML Schema integer 取值的限制。范围外、单位字符串、正号及周围空白等未支持表示返回 `unsupported_docx`，不据此宣称输入在所有 OOXML 版本下非法。
- 重复位置和 `clear` 只作为独立格式声明校验，不排序、去重、合并或求解最终制表位；不生成有效格式。样式/编号中的原有制表位解析、默认制表位、节声明和页眉页脚引用策略不变，也不扩大其他父节点的内容白名单。

完整包、关系、XML 节点/文本/深度以及原有块、段落、表格和输出预算均保留；这些格式节点继续计入 XML 限额，不因无正文而跳过。原有继承隐藏文字、布局、合并表格等限制仍适用。默认模式仍拒绝页眉页脚；只有显式故事模式才检查并返回其受支持文本。结构及枚举参考 [Microsoft Open XML SDK 的 TabStop 定义](https://github.com/dotnet/Open-XML-SDK/blob/main/data/schemas/schemas_openxmlformats_org_wordprocessingml_2006_main.json)。

## 无辅助引用的正文段落节声明

未启用 `--include-headers-footers` 时，新增接纳正文顶层 `w:p/w:pPr/w:sectPr` 的有限、无引用格式子集，适用于完整正文报告、text/Markdown/HTML 导出以及显式正文图片模式。此前仅因这些声明失败的普通多节文档可继续提取；这是兼容性扩展，不是完整分节或 Word 排版支持。

**只保留已存储正文，不重现节布局。** 节声明经检查后被忽略，不生成分页/分栏符、页码或额外文字，不删除它所在的段落，也不改变段落、空段落、表格及真实 `w:t`/TAB 的顺序。`layout_breaks` 仍只记录原有显式 run 分页/分栏符，不记录节边界；`type=nextPage/oddPage` 等不证明实际出现了新页或空白页。页面大小、方向、页边距、列、文档网格和首页布局均不应用，成功警告明确这些损失。JSON/text/Markdown/HTML 不保留节属性目录；不得据此宣称还原了页面、列阅读顺序、可见性或页面总数。

新增范围有以下明确限制：

- 只检查正文**顶层**段落的直接声明，且每个 `pPr` 至多一个、必须为其最后一个子节点。表格单元格、run、样式、辅助故事或其他嵌套上下文不因此新增节支持。空节声明可接受，但不合成默认值。
- `sectPr` 仅允许 Word 命名空间的 `rsidRPr/rsidDel/rsidR/rsidSect`，若有则必须为八位十六进制惰性修订标识。只允许按以下顺序出现、各至多一次的无子元素声明：`type/pgSz/pgMar/cols/titlePg/docGrid`。所有结构文本只允许 XML 空白；未知属性、关系属性、扩展、修订子树、嵌套文字、命名空间伪装和重复/乱序声明均拒绝。
- `type` 的可选 `w:val` 为 `nextPage/nextColumn/continuous/evenPage/oddPage`。`pgSz` 只允许可选的 `w/h`（0–31680 twips）、`orient`（portrait/landscape）、`code`（0–65535）。`pgMar` 必须具有 `top/right/bottom/left/header/footer/gutter` 七个属性：top/bottom 支持 -31680–31680，其余 0–31680。它们是排版声明，不是页眉页脚部件引用。 `type` 及其 `val` 可缺省时不补默认值；[微软的实现差异说明](https://learn.microsoft.com/pt-pt/openspecs/office_standards/ms-oi29500/b2b9f696-2920-492c-9241-2a7b9ab6604e) 区分了标准中 val 可选与 Word 实现要求有值。本提取器接纳无 val 的空声明，不据此证明 Word 会接受或如何排版。
- `cols` 不支持嵌套 `col`，只允许可选 `equalWidth/sep` 常用 OOXML 布尔值、`space`（0–31680）、`num`（1–45）。`titlePg` 只允许可选布尔 `val`。布尔值仅为 `true/false/on/off/1/0`。`docGrid` 只允许可选 `type`（default/lines/linesAndChars/snapToChars）、`linePitch`（0–31680）、`charSpace`（有符号 32 位整数）。不计算这些值之间的版面效果或约束。
- 数值只接受 ASCII 十进制整数，在允许负数的位置可有负号；正号、周围空白、单位表示和超出上述范围的值返回 `unsupported_docx`，不是对全部合法 OOXML 值的判定。这里的数值范围是明确的受支持子集，尤其 `cols/space` 和 `docGrid/linePitch` 的 31680 是本实现范围，不声称是完整规范上限。结构、枚举及页尺寸/页边距等校验参考 [Open XML SDK 定义](https://github.com/dotnet/Open-XML-SDK/blob/main/data/schemas/schemas_openxmlformats_org_wordprocessingml_2006_main.json)；节声明位置和公开库样例见 [python-docx 的 sections 分析](https://python-docx.readthedocs.io/en/latest/dev/analysis/features/sections.html)。

**不启用或跳过辅助故事引用。** `headerReference/footerReference/printerSettings`、脚注尾注、页码设置、页边框等超出此新增子集，整体失败；新增节子树中的任何 `r:id` 属性也不被忽略。默认主文档 header/footer 关系仍拒绝，即使未被使用或有首页/偶数页开关；原有正文外部超链接仅保留惰性元数据，其他外部关系仍拒绝。声明 `titlePg` 不会解析、寻找或输出首页页眉。全包仍按既有规则有界解压、检查 CRC、XML 和关系，因此不能把“不提取辅助故事”理解成“不读取包内辅助字节”。孤立辅助 XML 仍只有原有语法/预算检查，不输出其文字，也不新增完整 schema 验证。

显式 `--include-headers-footers` 保持原有故事处理、引用目录、验证范围和累计预算，不使用此新增段落声明验证器；最终 `body/sectPr` 也保持原有有限格式检查。旧模式成功不意味着通过这套新增严格检查。正文域（包括 PAGE/NUMPAGES/SECTION/SECTIONPAGES）仍不支持，不能把节声明当作执行域或信任缓存页码的许可。输入、解压、完整 XML/关系检查及现有节点/深度/块/段落/单元格/输出预算都不改变；不跳过未输出内容，不新增包缓存或按节重置预算。

## 可选的独立页眉/页脚存储文本

```sh
fileforge --root /path/to/files --json extract document.docx --format docx --include-headers-footers
```

此选项默认关闭，只适用于 DOCX 的完整结构报告；与 `--to` 冲突，因此不能用于选定文本/Markdown或文件发布。未指定时保持既有行为：页眉/页脚关系仍拒绝，JSON 不新增 `header_footer_stories`。启用且没有页眉/页脚时该字段为 `[]`。`document.blocks/text/markdown` 始终仅含正文，不把辅助文字插入正文，也不增加页码或重复显示内容。

启用后的 `document.header_footer_stories` 是按包内路径字典序排列的独立部件数组，每项包含：

- `kind`：header 或 footer；`part`：解析后的包内路径。
- `references`：实际主文档引用声明，保留 `relationship_id`、`reference_type`（first/even/default）、`section_declaration_index`。序号从 0 开始，按正文顶层段落 pPr/sectPr 和最终 body/sectPr 的 XML 遍历顺序计数，含没有页眉/页脚引用的节声明。它不是页面序号或已计算的节应用范围。
- `blocks/text/markdown`：该部件的受限段落和简单表格，使用原有存储文本与转义表示。
- `layout_breaks`：该部件的显式分页/分栏符；段落索引在部件内从 0 开始，包含表格格内段落，不混入正文索引。

同一部件被多个关系或多处节声明引用时，只解析并输出一次内容，保留全部有效引用。相同节声明中重复同 kind/type 的引用拒绝；关系 ID 重复、未被引用的主文档 header/footer 关系、类型冲突、缺失目标或错误 content type/root 均拒绝。只接受内部关系及对应 header+xml/footer+xml 内容类型和 Transitional hdr/ftr 根元素。未连接到主文档的孤立部件不是本功能输出对象，其既有 XML/ZIP 检查不等于语义提取。

**不计算分页或应用关系。** 不解释继承、偶数页开关、首页开关、节范围、视觉顺序、可见性或打印行为。first/even/default 只保留声明，不证明该内容实际显示；字典序也不是视觉阅读顺序。正文中受支持的节属性仍被忽略。报告 `fidelity=stored_body_and_separate_header_footer_stories` 和 `docx_header_footer_stories` 警告明确该边界，不代表完整 Word 文档内容。

**辅助部件仍为窄子集。** 支持段落、简单表格及有限格式，现可接受常见 Header/Footer 的直接段落样式 `pStyle` 声明，并在每个 story 的 `paragraph_styles` 保存部件局部 `paragraph_index`、原 `style_id` 与 `primary_style_exists`。存在性只查询已经验证的主 styles 部件，不解释继承、默认样式、可见性或样式生成的编号；缺失样式仍保留 false，不能据此证明没有隐藏效果。正文与辅助段落的直接样式 ID 字节累计最多 1 MiB；编号声明的原有独立元数据预算不变。辅助 pStyle 必须为无子节点、只有 w:val 的非空声明。

辅助根现在仅额外允许 `mc:Ignorable`（MC 标准命名空间）作为惰性声明，原字符串保留在 `compatibility_ignorable`，缺失为 null。最多 1024 UTF-8 字节、16 个不重复 ASCII 前缀；前缀必须在该根实际绑定到非空非核心/保留命名空间，不能引用未声明前缀、xml/xmlns、Word 正文/关系/MC 等核心命名空间。此保守子集拒绝命名空间 URI 中的实体/字符引用和空白/控制字节，避免转义后的核心命名空间或空白绕过检查；不宣称支持全部合法 namespace URI 拼写。namespace resolver 仅核验声明，不访问 URI，也不实现 MC 的忽略、替代内容或回退语义。**即使声明为 Ignorable，实际未知子节点仍会失败，不能借此跳过内容。** 其他根属性、MustUnderstand、AlternateContent 等仍不支持，底层既有格式属性子集不因此扩展为完整 schema 校验。

辅助编号 numPr、超链接、节声明、非空关系文件、不支持的字段、图片/绘图及嵌入内容仍拒绝；仅有限复杂 PAGE/NUMPAGES 缓存受支持（见下节），其他自动页码结构仍可能失败，不静默丢失。辅助段落/run/table 样式都不解析继承，继承隐藏文字或样式生成的列表标签仍可能影响实际显示。正文原有的惰性链接/编号处理保持不变；不跟随任何外部目标，不进行网络访问。

**全局预算。** 最多 32 个唯一辅助部件、1024 条引用，引用 ID/type 及唯一目标路径累计最多 1 MiB，重复引用的字符串重复计量。正文和唯一辅助部件共享 10000 块、10000 段落、10000 表格格数、10000 显式分页/分栏符上限；所有正文/辅助 text 总字节与所有 markdown 总字节分别最多 8 MiB。启用时另外累计检查所有受检 XML/关系及实际辅助 XML 的总节点数，最多 100000。输入、ZIP 解压、XML 深度和最终 JSON 限额不变。重复内容引用不重置或重复消费内容预算，引用目录有自己的预算；任一失败都不返回部分 document。

这些是有界解析/输出限制，不是 OS 硬内存、硬超时或运行中取消保证。与既有实现相同，不防并发输入内容改写。新增公开结构字段对 Rust 结构字面量调用方有源码兼容影响；默认 JSON 字段通过省略保持兼容。核心测试覆盖正文/辅助隔离、共享部件去重、Unicode 字节索引、恶意关系与内容类型、部件/引用/元数据/累计 XML/输出边界；CLI 测试覆盖参数冲突、默认不变、能力发现和失败无部分输出。

## 辅助页眉/页脚中的复杂 PAGE/NUMPAGES 域缓存

仅 `--include-headers-footers` 的辅助部件支持此子集，正文默认域拒绝策略不变。接受同一段落内、不嵌套的以下次序，每个边界/指令 run 只能有一个字段节点，可带既有受支持 rPr：

1. `w:fldChar w:fldCharType="begin"`。
2. 一个或多个 `w:instrText` run，串接后的指令按 ASCII 空白分词，只接受大写 `PAGE` 或 `NUMPAGES`，可带唯一的 `\* MERGEFORMAT`。不会执行该指令或格式开关。
3. `w:fldChar w:fldCharType="separate"`。
4. 已存储的受支持普通 run，至少出现一个 `w:t`。显式空 `w:t` 是空缓存，允许；没有 `w:t` 是缺缓存，拒绝。缓存文字可以是任意存储字符串，不验证为数字或正确页码。
5. `w:fldChar w:fldCharType="end"`。

指令文本不拼入提取文字；仅缓存按源顺序拼入该辅助段落的 text/Markdown。缓存中的 TAB、换行及显式分页/分栏符沿用普通 run 的文本规则（后者转 LF 并保留 layout_breaks），不据此计算布局。不会计算实际页数、应用页面编号格式、刷新缓存、执行公式或访问外部目标。**缓存可能过时或错误，成功不证明它等于 Word 当前显示值。** 完整报告警告明确上述风险。

每个 story 的 `cached_fields` 按出现顺序保留 `paragraph_index`、`start_byte/end_byte`（段落 UTF-8 半开字节跨度）、`field_type`、`stored_instruction`（串接后原指令）、可空 `locked/dirty`（begin 上的声明）及恒为 false 的 `cache_refreshed`。空缓存首尾相等；表格段落索引仍在该部件内计数。dirty/locked 缺失与 false 区分，只保留、不执行其更新语义。

所有辅助部件共享最多 10000 个字段、1 MiB 指令元数据；每条指令最多 256 UTF-8 字节，拆成多个 run 不重置上限。缓存计入既有全篇 text/Markdown 预算，字段和标记也计入全篇 XML 节点预算，因此实际可接受数量还受其他预算限制。共享部件仍只解析/计量一次，任何超限整体失败。

非法次序、重复边界、嵌套或跨段落域、字段内非 run 节点、未知指令/开关、无缓存、未知字段属性、无效布尔值及不支持的缓存内容均拒绝。仅 begin 允许 fldLock/dirty，instrText 和缓存 w:t 仅允许合法 xml:space。`fldSimple`、小写/其他指令拼写、复杂字段中的链接/嵌入内容仍未支持；不以“常见 PAGE 支持”宣称全部 Word 域兼容或完整页面提取。

## DOCX → 独立离线 HTML

`fileforge --root ./inputs convert report.docx --format docx --to html` 将同一严格正文子集转换为 UTF-8 独立 HTML。`--json` 返回 `html`、`output_sha256` 和报告；裸 stdout 只有产物，警告和摘要在 stderr。可使用既有成对 `--output-root` / `--output`，不覆盖发布的平台、文件系统及持久性限制完全沿用[发布契约](atomic-output.md)。这不是 Word 渲染或视觉保真转换。

- 正文按 XML 顺序输出 `<p>` 和简单矩形 `<table><tbody>`；每个表格单元格保留独立段落，不发明表头。空段落保留；缺少行或单元格的空表结构仍由现有解析器拒绝。没有自动标题或列表标签。
- 全部源文本只进入文本节点，`& < > " '` 转义，CR 编码为字符引用，LF/TAB 保留；固定 CSS `white-space:pre-wrap` 只帮助呈现文本，不恢复原格式。浏览器空段落、空白及换行的视觉表现不保证与 Word 一致。
- 固定 CSP 为 `default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'`；仅包含固定内联 CSS，不生成脚本、活动超链接、嵌入图片、表单或远程资源。超链接显示文字仍保留，但目标和书签、编号/样式及换页来源元数据不进入 HTML。URL 字符串作为普通文本不会被转换成链接。CSP 不是源文本转义的替代，亦不保证浏览器扩展不改变页面行为。
- 不恢复分页、分栏、样式、编号、可见性或视觉阅读顺序；显式源换页/分栏仍只是提取器的 LF 替代。可能包含未解析继承样式下的隐藏文本。默认仅支持不含图片的正文子集；显式 `--include-pictures` 可启用下述固定缺图标记模式。不接受 `--include-headers-footers`，有页眉/页脚或其他默认不支持结构仍整体失败。
- 既有 ZIP/XML、4 MiB 输入、结构和元数据检查不变；完整解析正文，并保留 **8 MiB 纯文本** 上限，不生成未使用的 Markdown。因此仅因 Markdown 转义膨胀超过 8 MiB 的文档，不再阻止 text/HTML 输出。所有段落和表格共享 **16 MiB HTML** 上限，转义后字节计入预算；JSON 上限 **32 MiB**。失败不返回部分 HTML，且不发布文件。stdout 的操作系统写入错误仍不能回滚已写入的字节。HTML 不是 Unicode/终端内容净化器。
- 只接受 `--to html`；`--sheet` / `--sheet-index` / `--range` / `--value-policy` 等不适用参数明确拒绝，不静默忽略。

`fileforge --root ./inputs verify report.docx --format docx --to html --against report.html --json` 从同一受限已打开源句柄重新生成完整 HTML，逐字节比较另一文件并报告两者 SHA-256；不输出重生成内容、不写文件。匹配退出 0，不同退出 6，来源与对照文件同身份、超限或解析失败不返回比较证据。仍是当前版本与明确参数的可重复字节检查，不是语义/视觉/Office 验证，也不是锁定快照；对照文件限 `min(--max-bytes,16 MiB)`。

## 显式正文 inline 图片引用与原图导出

`extract INPUT --format docx --include-pictures` 显式扩展完整报告的正文子集：支持正文及简单表格段落中的有限 DrawingML inline 图片，返回 `document.pictures`，并按 XML 存储顺序插入固定 `[Picture N: image content not extracted]` 文本标记。**默认提取、未启用选项的DOCX→HTML和既有text/md路线仍拒绝图片**。在extract命令中，此选项与 `--to`、`--include-headers-footers`、`--include-merged-cells` 冲突，不做组合故事或页面索引推断。

### 接纳范围与来源

- 只接受 `w:drawing/wp:inline/a:graphic/a:graphicData/pic:pic`，graphicData 的 URI 必须是 DrawingML picture。子节点有明确顺序、单例和属性白名单；需要 extent、docPr、图片非视觉属性、内部 `a:blip r:embed`、stretch/fillRect 以及 rect 几何声明。可接受空或缺省 avLst、有限 xfrm、srcRect、effectExtent 和 noChangeAspect 声明，均不用于布局或图像处理。
- 数值声明仅做当前实现的有界整数检查：尺寸/距离/ID 为 u32，偏移/效果/旋转声明为 i32，裁剪/fillRect 声明限 -100000..100000；这不是完整 OOXML 数值有效性或视觉结果保证。wp:docPr ID 必须非零且全篇唯一；pic:cNvPr ID 只作有界声明，不作为图片索引。
- 图片关系只能来自 `word/document.xml`，必须内部 `image` 类型且部件存在；没有用户可输入的 ZIP part 读取参数。内容类型必须显式声明 PNG/JPEG，可使用大小写规范化的 Default 或精确 Override。重复声明、大小写冲突，以及选定图片同时存在但不一致的 Default/Override 均保守失败；不依据文件扩展名猜 MIME。未实际使用的主文档 image 关系也失败。
- 首版拒绝浮动 wp:anchor、VML、AlternateContent、图表、组合形状、OLE、外链 r:link、图片超链接、图片效果扩展、非矩形几何和未知节点/属性；页眉/页脚图片不接纳。普通文本的既有格式限制不变。未知 DrawingML 属性不会被 `mc:Ignorable` 授权忽略。
- N 是正文 XML 遍历顺序的一基**图片发生序号**，包含表格段落；不是页码或视觉顺序。同部件重复引用有不同 N，但共享包内目标。每项保留来源关系/part、docPr ID、两组不可信名称/title/descr；这些元数据不插入正文，也不生成活动链接。`paragraph_index` 包含表格内段落；`start_byte/end_byte` 是该段落中生成标记的半开 UTF-8 字节跨度。
- 提取仅返回引用和标记，`image_payload_verified=false`、`image_decoded=false`，不检查图片编码、不导出字节、不渲染或 OCR。名称/alt 内容可能含敏感信息，不能把标记当源图文字或可见文字。

### 共享预算和单张原字节导出

图片模式保持单输入句柄、一次 ZIP 解包，再复用一次已解析 XML 图；所有 `.xml`/`.rels`（包括未选内容）共享 **100000 节点**，实际经关系解析的非 `.xml` styles/numbering XML 也计入。输入 4 MiB、单部件 8 MiB、实际解压总量 32 MiB，原正文文本/Markdown、段落/表格、关系等预算不变。所有图片引用发生数共享 10000 上限，复制的关系 ID/part/MIME/名称与说明字符串合计共享 1 MiB；原始图片不会按引用数复制或重新解包。源码全部接纳后才选择输出，选择不是隐私边界或预算绕过手段。

`extract-image INPUT --format docx --picture N --output-root DIR --output chosen.png --json` 使用同一显式正文图片子集，完整检查文档后移动选定部件的原始字节，调用与 PPTX 相同的[PNG/JPEG 有界检查和单文件发布](pptx-extraction.md#单张内嵌-png-原始字节导出)。`extract-image` 不给 `--format` 时仍默认 `pptx`，保持原接口；DOCX 必须明确指定。输出名始终是用户选择的安全叶文件名，与包内 part 路径无关；JSON/裸 stdout 只有收据，绝不含二进制。收据中的同 part 引用列出图片序号、段落索引及跨度。

这是原始完整图像，不应用文档尺寸、裁剪、旋转、遮挡、隐藏、主题或效果，可能暴露文档中不可见像素。PNG 的元数据或 JPEG APP/COM 可能包含私密文本、EXIF/GPS、设备信息和嵌入缩略图。原样保留，不解析其中 offset/URL，不预览、净化、解码或送给外部视觉工具；压缩像素/熵数据仍可能无效或危险。图片声明成功不代表编码验证成功，严格检查失败不会发布文件。文件碰撞、未知结果及 Windows/macOS 持久性未确认规则完全沿用现有发布契约。

## HTML 显式缺图兼容模式

```sh
fileforge --root ./inputs convert report.docx --format docx --to html --include-pictures
fileforge --root ./inputs --json verify report.docx --format docx --to html --include-pictures --against report.html
```

此选项使带受支持正文行内图片的文档可以转换周围文字，而不因这些图片整体拒绝。**图片内容实际上不包含在HTML中**：复用上述严格DrawingML inline子集及全篇关系/内容类型/预算检查，按源XML出现顺序只插入固定`[Picture N: image content not extracted]`文字。段落和表格格内顺序保持；同一图片部件被引用两次就有两个不同序号，不合并内容位置。不是视觉顺序、页面或图片位置还原。

不生成img/data URL、活动链接、像素、OCR或导出文件；不从图片元数据复制alt/title/name、包内part路径或关系目标。正文中本来就有的URL/相同字符串仍作为转义的普通文本保留，不能将此当作隐私清洗。原正文还可以仿冒相同标记，标记不是认证注释。CSP、固定CSS和文本节点转义保持不变，尺寸/裁剪/旋转/遮挡/隐藏/效果不应用。

图片声明只允许既有PNG/JPEG类型和内部关系；**图片负载不做像素解码或编码有效性检查**，即使无效负载也可能得到缺图HTML，这不证明原图安全。原图导出仍是独立的extract-image受限检查路线，不由此选项调用。浮动anchor、VML、AlternateContent、图表、外链/未使用的主文档图像关系、未知节点及其他不支持结构仍整体失败，不能借助“缺图”跳过未知内容。页眉/页脚及其图片仍不支持组合输出。

单源句柄、一次ZIP解包，复用正文图片模式的全篇XML节点/保留字节、元数据和文字预算；不会因为最终不输出图片元数据而免除其预算。所有源部件均按现有规则检查，无选页/选图绕过；与普通DOCX HTML路线相同，保留8 MiB正文纯文本预算，不生成或计量未使用的Markdown。HTML仍最多16 MiB，JSON/发布回执仍最多32 MiB。失败不输出或发布部分HTML，既有原子不覆盖/持久性回执语义不变。

成功报告含`docx_html_missing_pictures`警告；`docx_picture_content_omitted`损失项记录被替代的图片出现次数。文件回执明确`include_pictures=true`及`picture_content=omitted_fixed_text_markers_only`，不带图像目录或二进制。原默认JSON和未启用路线字节不变，未启用时含图片来源仍失败。

仅convert/verify的DOCX→HTML可使用此参数；其他格式/目标、sheet/range/slides/all-sheets/value-policy或include-headers-footers仍拒绝。extract的既有include-pictures仅用于完整报告，其与--to冲突不变。

verify须使用该模式才能接纳带图片的同一来源；只比较**生成HTML字节**，不核对省略的像素或元数据。仅改变图像负载/alt/name且结构仍受支持时，HTML可能完全相同且verify匹配；不能据此推断图片内容相同。无图片的兼容文档在两模式下也可能生成相同HTML。仍不锁定源快照。

测试覆盖重复引用/正文与表格顺序、Unicode与恶意正文转义、源图片元数据缺省、默认拒绝、无效像素不冒称验证、外链/路径/未知结构/全篇XML失败、HTML扩张预算、参数冲突、明确文件回执/不覆盖以及同模式verify。独立评审检查原DOCX HTML字节兼容；没有运行图片解码器或Office渲染器。


<a id="显式合并单元格子集"></a>

## 显式合并单元格子集

```sh
fileforge --root /path/to/files --json extract sample.docx --format docx --include-merged-cells
```

**默认仍拒绝合并单元格。** 在 `extract` 中，`--include-merged-cells` 仅扩展 DOCX 完整正文报告，与 `--to`、`--include-pictures`、`--include-headers-footers` 冲突。MCP 提取不开放该选项。`convert` 和 `verify` 的 DOCX → HTML 另有[显式模式](#html-显式合并单元格子集)。Rust 提取入口为 `docx::extract_with_merged_cells`。

- 只支持单元格直接 `tcPr/gridSpan` 和 `tcPr/vMerge`：`gridSpan` 为正十进制整数；`vMerge` 接受 `restart`、`continue` 或无值（延续）。不支持旧式 `hMerge`、省略网格位置、嵌套表格或不完整矩形网格。
- 每行按跨度展开后必须等宽；若有 `tblGrid`，展开宽度必须与其中列数一致。纵向延续必须匹配紧邻上一行、同起始列及同列跨度的活动锚点。延续单元格仍须含段落，且所有解析后段落文字必须为空；有文字时整个提取失败，不静默丢弃。
- `document.blocks` 保持原 `kind=table` 与 `rows` 形状。锚点保留源段落文字，横向覆盖位置及纵向延续位置填空段落数组 `[]`，不复制锚点文字。`text` 与 `markdown` 都按此矩形网格输出；Markdown 不生成 `rowspan`/`colspan`，不渲染合并外观。
- 仅启用本选项时增加 `document.merged_cells`（没有合并时为 `[]`）；默认报告省略该字段。每项包含零基 `block_index`（正文块索引）、`row_index`、`column_index`，以及正整数 `row_span`、`column_span`。记录横向跨度大于 1 或显式纵向 restart 的锚点；没有后续延续的 restart 也可保留为一行跨度，不等于视觉上存在多行合并。
- 超链接、编号等 `paragraph_index` 仍按实际源段落计数，包括纵向延续格中的空段落；为覆盖位置补出的空数组不增加段落索引。不要把展开后的格数当作段落数。
- 全正文累计表格预算按**展开网格位置**计量，上限仍为 10000；输入、段落、块数、关系及输出等已有预算不放宽。成功报告的 `fidelity=stored_body_text_and_merge_geometry`，附 `docx_merged_cells` 警告。默认 JSON 字段保持省略，但新增公开 Rust 结构字段会影响直接构造 `Document` 字面量的调用方。

合并几何保留源表格的跨度和存储文字。Word 布局、样式继承、可见性、分页及表头语义仍取决于源应用。测试范围见[测试指南](testing.md#docx-合并单元格普通样本回归)。

<a id="html-显式合并单元格子集"></a>

## HTML 显式合并单元格子集

```sh
fileforge --root ./inputs convert report.docx --format docx --to html --include-merged-cells > ./inputs/report.html
fileforge --root ./inputs --json verify report.docx --format docx --to html --include-merged-cells --against report.html
```

显式选项按同一 [合并单元格子集](#显式合并单元格子集) 校验完整源文件。HTML 以 `rowspan`/`colspan` 输出锚点跨度，省略已覆盖位置，并按源顺序输出锚点段落和其他格。正文仍按静态 HTML 规则转义。纵向延续格含文字、跨度不匹配或网格不完整时，转换整份失败。单个 `colspan` 最多为 1000，超出时拒绝转换，防止浏览器缩短跨度。[HTML 表格规范](https://html.spec.whatwg.org/multipage/tables.html#attributes-common-to-td-and-th-elements)

选项仅适用于 DOCX → HTML，不能与 `--include-pictures` 组合。转换沿用展开网格的 10000 格上限、8 MiB 正文文字、16 MiB HTML 和 32 MiB JSON 回执上限。文件发布回执包含 `include_merged_cells=true`，报告中的 `docx_html_table_spans` 说明保留了哪些几何。核对字节时使用与转换相同的选项。Word 样式、尺寸、边框和分页仍在视觉渲染的范围内。

## 直接 run 拼写提示 noProof

正文、表格、正文超链接 run，以及显式启用的页眉/页脚和原已受支持缓存域 run 中，直接 `w:rPr/w:noProof` 现可作为惰性拼写提示接纳。此前仅因该声明失败的文件可以成功，这是受限兼容扩展，不是文档损坏修复。该属性只控制拼写/语法检查提示；提取器不执行这些检查，也不恢复提示标记、文字外观、样式继承或可见性。文字、空白、段落顺序、链接与域的既有元数据不因此改变，成功警告明确这一点。

新增叶节点必须无子元素，结构文字仅允许 XML 空白（空格、TAB、CR、LF）；每个实际 run 的 `rPr` 至多一次，只允许可选 `w:val`。值只接纳 `0/1/true/false/on/off`；缺省也可接纳。其他词法、属性、关系属性、命名空间伪装、嵌套文字、扩展和重复声明均拒绝，不将新名称加入通用格式白名单。此验证只限新增直接声明，不将旧父属性检查或样式/编号支持范围宣称为完整 schema 验证。

`vanish/webHidden/specVanish`、数学、snapToGrid 等原不支持声明、未知域和其他关系仍按原范围拒绝，不能用 noProof 绕过。默认仍不输出或接纳带引用的页眉/页脚；只在原显式故事模式中处理对应 run。原全包读取、ZIP/XML/关系校验、文本与节点/块/单元格/输出预算保持不变，声明不会在预算计量前删除或跳过；失败仍不返回部分正文或发布文件。

语义参考 [Microsoft noProof 定义](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.noproof?view=openxml-3.0.1)，正常生产器接口见 [python-docx Font.no_proof](https://python-docx.readthedocs.io/en/latest/_modules/docx/text/font.html)。这不是通用 Word 拼写、语法或显示兼容性认证。
