# PPTX 幻灯片本地存储文本提取契约

CLI 默认使用 OOXML `lossy` 兼容策略；库的 `Policy::new()` 默认 `strict`。下文未特别注明的 4 MiB 输入、8 MiB 单部件和 32 MiB 解压预算描述严格模式；兼容模式分别为 64 MiB、32 MiB、128 MiB，仍受 `--max-bytes` 和 XML/文本/结构预算限制。实际发生兼容省略时，所有表示与图片导出保留 `lossy_partial_content` 和逐项 `losses`。常规范围说明在 `notices`，实际风险仍在 `warnings`。参见[兼容策略](ooxml-compatibility.md)与[诊断分类](integration-contract.md#诊断分类与消费方迁移)。

`extract <input> --format pptx` 显式读取受限 Transitional PPTX，返回每张幻灯片**本地部件中已存储的文本与有限图片引用元数据**。不是完整演示文稿文本、可见文本、渲染、PPTX → 图片/PDF 渲染或完整 OOXML 验证。扩展名不参与选择，`inspect` 的演示文稿家族候选不代表通过此提取子集。

**准入策略**：CLI 默认 `--ooxml-compatibility lossy`，可省略 `notesMasterIdLst`/`extLst`/`custDataLst` 等演示级元数据、惰性 `a:hlinkClick` 提示、不含正文的图表/SmartArt 图形框，以及 WPS「expanded」文件中未被 `sldIdLst` 引用的孤立 slide 部件；所有省略写入 `report.losses` 并降级 `fidelity=lossy_partial_content`。母版/版式继承文字、图表内容、备注省略。显式备注工作流见[演讲者备注](#演讲者备注)。`--ooxml-compatibility strict` 保持本文其余部分描述的历史严格子集。完整契约见 [OOXML 兼容策略](ooxml-compatibility.md)。

**结构性文本检查收紧。** 本格式原有结构检查位置只允许 XML 空白（空格、TAB、CR、LF），裸 NBSP、U+2028 等非 XML 空白，包括实体/CDATA 写法，返回 `invalid_pptx`，不再静默丢弃。此范围包括已检查的幻灯片、表格、受支持声明和关系容器；未选内容也在原有完整输入检查范围内。这是对旧版错误接纳输入的兼容性收紧，旧版成功不证明结构有效。实际 `a:t` 文字与属性值仍按原规则保留，XML 空白仍可用于格式化。既有子元素白名单、预算和其他格式的行为不变；原先仅做 XML 解析的辅助部件不会因此新增语义检查，也不构成完整 schema 验证。

```sh
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract slides.pptx --format pptx
```

要发布仍可编辑的 PPTX 选页产物，使用 `pptx-slice`。该命令按演示文稿关系保存所选页，自身只处理文件包。检查选页映射和省略回执，再用实际渲染核对版式。 [PPTX 选页合同](integration-contract.md#可编辑-pptx-选页)

<a id="顺序空白页与可见性"></a>

## 一、顺序、空白页与可见性

主部件由包根 officeDocument 关系定位；幻灯片顺序由 presentation 的 `sldIdLst` 及其关系确定，不按 ZIP 顺序或 slide 文件名排序。重复 ID/目标、缺失或错误类型目标、未被引用的 slide 部件拒绝，不任意补入或选择。幻灯片 ID 要求至少为 256；不等于展示序号。

空白和隐藏幻灯片均保留。`index` 是从 1 开始的展示顺序，`id` 是源 slide ID，`part` 是解析后的包内路径。`hidden` 仅反映 slide 自身 `show`（缺失默认 true）的取反，不计算对象隐藏、继承、遮挡或实际放映行为。

形状按 XML 顺序遍历，组形状递归展开；不是视觉阅读顺序。保存普通形状/文本框中的本地段落和简单矩形表格，空段落保留。无文本形状和连接线可被接受，但不产生文本块，形状身份、分组和几何不会保留到输出。

<a id="明确省略的内容"></a>

## 二、明确省略的内容

**母版、版式和主题的文字不合并到幻灯片。** 其 XML 和关系接受有限检查，但不做内容语义解释或继承求解，不复制模板提示文字，不解析占位符替换、页脚/日期/页码、主样式或列表标签。局部 placeholder 中实际存储的文字按普通文字处理；这不保证它是有效显示内容。

文字可能因形状或样式隐藏、位于画布外、被遮挡而不可见，仍可出现在输出。字体、字号、颜色、强调、布局、动画、项目符号/编号、自动换行和视觉阅读顺序不重现。打印设置忽略。成功不能证明抽取了全部展示文字，或已排除不可见文字。

<a id="受支持的局部内容与拒绝范围"></a>

## 三、受支持的局部内容与拒绝范围

- DrawingML 普通 run 的 `a:t` 顺序连接，实体被解码，`a:br` 转为换行。保存解析后的空格/Unicode，不保证原 XML 字节往返。
- 表格须有非空列网格，每行格数与网格一致，每格有至少一个段落。格内多段落保留，不把首行猜作表头。
- 有限格式/几何声明可接受但不输出；不支持的声明仍可能导致常见生产器文件被拒绝。
- 现有本地段落属性（普通/表格段落、受支持字段的 `pPr`，以及文本框 `lstStyle` 的 `defPPr`/`lvl1pPr`–`lvl9pPr`）允许受限的段前、段后和行距声明 `spcBef`/`spcAft`/`lnSpc`。各项至多一次，按 `lnSpc`、`spcBef`、`spcAft` 的相对顺序出现在其他段落属性子元素之前，且必须恰有一个 `spcPts` 或 `spcPct`；唯一属性 `val` 只接受无符号十进制整数，范围分别为 0–158400（百分之一磅）和 0–13200000（百分之一千的百分比）。这是支持范围扩展，不是原文档损坏的修复；百分数字符串（例如 `150%`）、带正号或周围空白的数值仍超出本次词法子集，返回 `unsupported_pptx`；这不表示这些词法在 OOXML 中一概非法。
- 间距声明只校验后忽略，不生成空行、不改变段落文字/次序，不恢复视觉间距或继承；所有输出继续附带格式丢失警告。容器/值中的非 XML 空白文本、未知子元素/属性、关系属性、嵌套内容和扩展均拒绝；其他上下文不会因同名元素获准。原有全篇输入、ZIP/XML、文字、段落、形状和输出预算不变，隐藏/未选页同样先检查。母版/版式仍维持原来的省略范围，不新增格式求解。

整数范围和单选结构参考 [Microsoft Open XML SDK 的 SpacingPoints/SpacingPercent schema 定义](https://github.com/dotnet/Open-XML-SDK/blob/main/data/schemas/schemas_openxmlformats_org_drawingml_2006_main.json)，单位参考 [Microsoft 的 spcPts 说明](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.spacingpoints?view=openxml-3.0.1) 和 [python-pptx 的段落间距与 schema 摘录](https://github.com/scanny/python-pptx/blob/master/docs/dev/analysis/txt-para-spacing.rst)。
- 图片内容提取/OCR、图表、SmartArt/图示、音视频、OLE/嵌入对象、内容部件、不支持的字段类型或缺少缓存的 `a:fld`、备注、批注、不受支持上下文/动作的超链接和其他外部关系不支持。
- 合并或不规则表格、AlternateContent、未知 graphic frame、超出子集的形状/格式/关系拒绝。Strict、宏启用、加密、ZIP64 和不支持的压缩/XML 特性拒绝。

仅下述实际使用的幻灯片本地文字超链接可保留外部目标字符串；其他外部关系均拒绝，所有目标都不访问。主文档允许有限的幻灯片、母版及属性/主题/表格样式/打印设置关系；slide 接受 slideLayout 和受支持图片实际使用的内部 image 关系，未使用的局部 image/hyperlink 关系拒绝。版式/母版/主题内部的有限图像关系可作为被省略的辅助资源接受，不表示解码图片或提取其像素内容。包缩略图同样不输出。

**整体成功或整体失败。** 任意受检局部内容或关系超出子集，即使先前幻灯片已解析，也不返回部分 presentation。母版/版式被省略且不完整语义验证，是明确的支持范围，不应误读为全包所有内容均已验证。

## 幻灯片本地文字超链接：只保存不可信元数据

普通 `a:r/a:rPr/a:hlinkClick` 现可引用本幻灯片关系文件中的外部 hyperlink，以保留文字标签并返回惰性来源元数据。这是默认有限子集的明确兼容扩展：以前因普通文字链接失败的文件可以成功，但并未加入网络访问、动作执行或实时链接输出。

- 仅支持普通 run，包括形状、组内形状和简单表格的实际局部段落。`hlinkClick` 在此直接 `rPr` 内至多一次，必须为空叶节点，只允许非空 `r:id`；结构文字仅允许 XML 空白。未知/额外属性、tooltip、action、history、声音、扩展、嵌套文本、命名空间伪装和重复声明均拒绝。这是窄子集，不表示这些其他属性在 OOXML 中均非法。
- 关系 ID 必须存在且唯一，类型精确为 Office `hyperlink`，TargetMode 显式为 `External`，Target 非空。只在实际 presentation 引用的正常 slide 本地允许；母版、版式、主题、备注、主 presentation 和包根不因其声明为 hyperlink 而被放行。所有新增外部关系和关系容器有严格属性白名单，未被受支持文字 run 使用的 hyperlink 整体拒绝。
- 内部包/幻灯片跳转、shape/picture 链接、字段和换行/段落结束属性中的链接、列表/默认样式链接、mouseover、action/snd/extLst 仍拒绝。外部图片、媒体、OLE、模板等其他关系仍拒绝；混入一个受支持链接不改变这些拒绝策略。不使用删除关系或跳过子树的方式获得部分成功。

结构化完整结果的每个 `slides[]` 新增 `hyperlinks` 数组，无链接时为 `[]`；每个条目包含：

- `paragraph_index`：本幻灯片从 0 起的段落序号，含空段落、组内段落和表格单元格段落，顺序与现有遍历相同，不是 blocks 索引。
- `start_byte/end_byte`：标签所在段落 text 的 UTF-8 半开字节区间，允许空标签的相等偏移；不是 UTF-16/字符位置、整篇 text 偏移或视觉坐标。
- `relationship_id`、`target`、`target_mode`：原关系 ID、XML 解码后的原目标字符串、固定 `External`。不做路径解析、URL 规范化、scheme 安全检查、目标存在检查、访问或执行。多个 run 引用同一关系时逐次记录，不合并不同 span。

**目标可能包含私密信息，而且不是安全 URL。** 本地路径、查询令牌、凭据、mailto 地址或危险 scheme 的字符串都可能作为源数据出现在完整 JSON/非 JSON 结构报告，以及下游复制的 Agent 上下文和日志中，不脱敏。成功提取不证明目的地安全或授权 Agent 访问它；不得直接自动点击、下载或执行。分享报告前审查元数据。新增 `pptx_hyperlinks` 警告明确此风险。目标本身没有被跟随，本地文件内容和远程资源也不会被读取。

text、HTML、Markdown 和相应文件/verify 路线只使用原标签文字，省略目标与 span 目录，不生成 href、src 或 Markdown 活动链接。标签本身仍可能包含敏感信息或原本就是 URL，因此省略目录不是脱敏。转换保留的文本和字节不等于源链接语义、点击行为、继承样式或 PowerPoint 视觉效果；相关警告明确目标信息损失。

**先检查完整输入，后筛选输出。** 隐藏和未选页的链接、所有关系、实际文字及原有预算都先检查。全篇最多 10000 次链接引用，独立累计最多 1 MiB 元数据，逐次计 ID、Target 和 `External` 的 UTF-8 字节；重复引用仍重复计量。两个上限跨页共享，不因 `--slides` 或选择 text 而重置。原有全包关系 4096 条/1 MiB、输入/解压/XML 树/形状/段落/文字和最终报告预算保持不变。元数据先按全源准入，所以小输出也不能绕过超限或未选页错误。

JSON 字段为加法变化；公开 Rust `Slide` 新增字段，外部结构字面量调用方需更新。不完整校验旧格式父属性或整个 OOXML schema，非链接的原有支持范围不因此扩大。生产器的常规 run API 与上下文结构见 [python-pptx 文字文档](https://python-pptx.readthedocs.io/en/latest/user/text.html) 和 [超链接结构说明](https://python-pptx.readthedocs.io/en/latest/dev/analysis/txt-hyperlink.html)。

<a id="有限图片引用不读取图片内容"></a>

## 四、有限图片引用（不读取图片内容）

支持局部 `p:pic` 通过唯一 `r:embed` 引用包内 image 关系，且 content type **声明**为 `image/png` 或 `image/jpeg`。只核对包内目标存在和声明类型；不检查 PNG/JPEG 签名、尺寸、像素、有效编码或真实 MIME。即使图片字节不是有效图像，也可能成功返回引用。ZIP 解压长度/CRC 仍检查，但 CRC 不等于图片有效性验证。

picture block 是扁平对象，含 `kind=picture` 和：

- `index`：整个 presentation 的图片遍历序号，从 1 开始，含隐藏页和组内图片，不是 shape_id。
- `shape_id`：源非可视属性中的整数 ID；`name` 是源名称。
- `title` / `description`：源 title/descr，缺失为 null；空字符串与缺失区分。
- `relationship_id`、`part`、`declared_content_type`：关系 ID、解析后的包内路径和声明类型。
- `image_payload_verified=false`、`image_decoded=false`、`ocr_performed=false`：不应推断为已验证、解码或识别图片。

名称、标题和替代描述是**未信任的源元数据**，不是图像内容的证据，不作为正文文字输出。它们可能包含误导内容、敏感信息或类似指令的文字；消费者应作为数据处理，分享 JSON/日志前检查。非图片形状的名称/替代描述仍不保留。

合成 `text` 中仅添加固定 `[Picture N: image content not extracted]` 标记，不插入源 name/title/description。普通源段落也可能恰好包含相同标记；应以 JSON `blocks[].kind` 判定图片引用，不能从 text 字符串推断来源或图片数量。

不解码、不导出图片、不做 OCR、不渲染，因此图片中的文字和视觉信息仍然缺失。不重现裁剪、效果、几何或视觉位置。链接/外部图片、双重/缺失/错误关系、其他声明 MIME、图片效果/扩展、媒体/动作/OLE 等不支持并整体失败；允许的元数据不扩大成图片转换能力。

<a id="报告"></a>

## 五、报告

成功使用 `engine=fileforge-pptx-subset`、`input.detected_format=ooxml_presentation`、`input.evidence=bounded_transitional_pptx_subset_parse`、`fidelity=slide_local_stored_text_and_picture_references` 和 `pptx_subset` 能力说明（`notices`）。未指定 `--to` 时 `outputs` 为空、不写文件，`presentation` 包含：

- `format`：`pptx`。
- `slides`：每项含 `index`、`id`、`part`、`hidden`、`blocks`、`cached_fields`、`hyperlinks`。空白页的 blocks 可以为 `[]`。
- 段落 block：`{"kind":"paragraph","text":"..."}`。
- 表格 block：`{"kind":"table","rows":[[["格内段落 1","格内段落 2"]]]}`，即行 → 格 → 段落字符串。
- 图片 block：上述 `kind=picture` 的扁平引用元数据，不包含图片字节。
- `text`：每页前加 `[Slide N]` 或 `[Slide N (hidden)]` 标记；段落间换行，表格格间 TAB、行间换行、格内段落间换行。页标记是生成的分隔符，不是源文字。源文字也可含相同标记/TAB/换行，机器应使用 slides/blocks，不能靠拆分 text 恢复边界。

此 extract 接口不提供 Markdown、图片或渲染后标签；Markdown 使用下述独立 convert 路线。未指定 `--to` 时 CLI `--json` 返回报告；非 JSON 成功时先输出子集限制说明，再输出同一 JSON 报告，不是纯文本导出；普通提取失败只向 stderr 写诊断，stdout 为空。

<a id="固定预算与安全边界"></a>

### 1、显式 text 输出

```sh
# 原始 UTF-8 到 stdout，警告及 SHA-256 到 stderr
cargo run --locked -p fileforge-cli -- --root /path/to/files extract slides.pptx --format pptx --to text
# 选定文本及摘要的 JSON 报告
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract slides.pptx --format pptx --to text
# 已存在输出根中的实验性不覆盖文件保存
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract slides.pptx --format pptx --to text --output-root /path/to/output --output slides.txt
```

PPTX 仅支持 `--to text`，可配合 `--slides` 选择输出页；`--to md` 在打开根目录/输入前拒绝；此 extract 接口不提供图片、PDF 或 Markdown 导出。文件保存必须同时给出 output-root、output 和 to；output 为单一叶名称，不提供 `--out`。不按文件扩展名选择格式。未指定 `--to` 的完整提取报告不变。

- **raw stdout：** 写出原 `presentation.text` 的精确 UTF-8 字节，不再附加换行、BOM、警告或 JSON。该字符串本身含生成的 `[Slide N]`、`[Slide N (hidden)]`、`[Picture N: image content not extracted]` 及分隔换行。警告到 stderr；内容写出并 flush 后，stderr 输出 `Output SHA-256: ...`。普通提取失败只有 stderr 诊断，无正文。
- **JSON stdout：** 普通报告加 `output_format="text"`、顶层 `text`，成功带 `output_sha256`；没有完整 presentation/slides/blocks。普通提取失败 text=null、无摘要；序列化超限返回顶层错误信封。
- **文件模式：** 保存同一精确字符串；stdout 仅返回元数据完成报告（JSON 或人类可读），不重复正文。复用[实验性不覆盖发布](atomic-output.md)的平台/文件系统/目录权限约束，已有文件不覆盖。JSON 回执复用 `conversion`，其中 format=text、representation=slide_local_stored_text_and_generated_markers、rendering_performed=false；字段名不代表 PowerPoint 渲染。

摘要覆盖选定字符串的原始 UTF-8 字节，**包括生成标记和字符串原有换行**，不含警告、JSON 转义/包装/最后换行或回执。raw 摘要在 stderr，JSON stdout 在 output_sha256，确认文件发布在 publication.sha256。它不是源 PPTX 哈希、内容完整性认证或持久性保证。

已发布但目录持久性未确认仍可返回退出 1 和 published_not_durable，带字节数/摘要；publication_unknown 的发布状态/字节数为 null、无摘要，须核对目标，不能盲目重试或删除。Windows/macOS 确认发布遵循未确认目录持久性合同。stdout 写入本身不原子，I/O 失败可能截断；文件已发布后的报告失败也不意味着文件不存在。

**不提供渲染/可见文字保真。** 隐藏/空白页仍保留，母版/版式/主题文字仍不合并，图片像素、图片内文字及 OCR 均缺失。`pptx_selected_representation` 能力说明（`notices`）明确：选定 text 省略结构化页/段落/表格/图片引用元数据（含未信任 name/title/alt）、字段缓存来源目录及超链接目标/span，需要这些字段时不使用 `--to`。固定标记也可与源段落文字相同，不能由 raw text 反推页/图片来源或边界。省略元数据不等于正文已脱敏。

文本最多 8 MiB，含页/图片标记和分隔符；JSON/完成报告最多 16 MiB，含最终换行。JSON 转义可使小于 8 MiB 的文本先触发报告上限；文件报告不嵌入正文，仍在发布前检查报告预算。完整解析/关系/图片元数据/解压/XML 预算照常执行，选择 text 不跳过这些检查。`capabilities.pptx_selected_output` 公布该输出合同，`formats.pptx_output_targets` 为 `["text"]`，不扩展通用 convert/verify 路线。

### 2、按幻灯片序号筛选输出

```sh
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract slides.pptx --format pptx --slides '1,3-5'
cargo run --locked -p fileforge-cli -- --root /path/to/files extract slides.pptx --format pptx --slides '3,1' --to text
```

`--slides` 仅用于 PPTX，选择的是从 1 开始的源演示顺序，不是 slide ID、文件名或“可见页”序号。接受逗号分隔的规范十进制正整数或闭区间，例如 `1,3-5`；端点须同时在 1–256 和实际源页数范围内。拒绝空项、空白、前导零、0、逆序区间、重复页和重叠区间，不静默去重。选择字符串最多 2048 UTF-8 字节、最多 256 个逗号项；超出预算为安全拒绝/4，格式或页数范围非法为 `invalid_slide_selection`/2。

**输出保持源顺序而非参数顺序。** `3,1` 返回源第 1、3 页。保留原 slide.index、slide.id、part 和全局 picture.index，不重新编号，缺口不补空白占位页。选中的原空白/隐藏页照常保留，未选页不返回；text 页/图片标记沿用原序号。

选择存在时完整报告增加 `presentation.selection`：`requested` 为原始选择串，`source_slide_count` 为源页数，`returned_slide_count` 为返回页数，`selected_indices` 为按源顺序排列的选中页号，`parsing_scope="full_presentation"`。配合 `--to text --json` 时摘要位于顶层 `selection`，文件 JSON 回执位于 `conversion.selection`；raw 文件/文本内容只保留选中页标记，不嵌入选择摘要。未选择时上述 selection 字段省略，默认报告形状不变。附加 `pptx_slide_selection` 警告提醒输出非全演示文稿。

**筛选不是隐私、访问或解析预算边界。** 全部源包/幻灯片先解析，全部输入、ZIP 解压、XML/关系、形状、段落、图片元数据、保留文字及原完整 text 预算先执行，再过滤 slides 并重建 text。未选页的损坏、不支持对象/外部关系或超预算仍使整个操作失败，不返回选中页的部分成功结果；不能用选择绕过文件兼容性或资源限制。

最终 16 MiB JSON 序列化预算只计实际输出的筛选后报告。较小输出可避免最终 JSON 膨胀超限，但不能使原完整解析/text 超限的文件成功。`capabilities.pptx_slide_selection` 公布 max_expression_bytes=2048、max_terms=256、parsing_scope=full_presentation、full_source_core_budgets_before_filtering=true 和 emitted_json_budget=after_selection。其他格式使用 --slides 会在输入访问前以 invalid_arguments/2 拒绝；PPTX 的选择语法和实际页数验证发生在完整源解析之后。选择也不修复样式/可见性、模板继承、图片文字缺失等原有限制；源内容已经完整读取，不应将只返回部分页当作隔离或脱敏方案。

## 六、固定预算与安全边界

| 项目 | 上限 |
| --- | --- |
| 输入 | `min(--max-bytes, 4 MiB)`，最多额外读 1 字节检测增长 |
| 单部件 / 全包实际解压 | 8 MiB / 32 MiB，含省略的部件 |
| 幻灯片 | 256，筛选前源总数 |
| 选择字符串 / 选择项 | 2048 UTF-8 字节 / 256 个逗号项 |
| 形状（包含组、连接线和表格框） | 全部局部幻灯片合计 10000 |
| 段落 / 表格单元格 | 各合计 10000 |
| 保留局部文字 / 合成 text | 各 8 MiB，合成 text 包含页标记/分隔符 |
| 图片引用元数据字符串 | 独立 1 MiB，累计 name/title/description/relationship_id/part/declared_content_type；重复引用重复计量 |
| 图片引用数 | 计入全局 10000 形状预算 |
| 文字超链接次数 / 复制的链接元数据 | 全源共享 10000 次 / 独立 1 MiB，重复目标逐次计量 |
| 全包关系数 / 关系字符串 | 4096 / 1 MiB，计 Id、Type 和解析后的 Target 字节 |
| 全包保留 XML 节点 / 字符串 | 250000 / 32 MiB |
| 单 XML 部件 | 100000 节点、400000 事件、深度 64、每节点 32 属性（含命名空间声明） |
| 单 XML 节点文本/属性值 / 单 XML 树保留字符串 | 65536 字节 / 8 MiB |
| CLI 报告 | 16 MiB，包含最终换行及非 JSON 说明文字 |

另继承 [ZIP 元数据预算](container-inspection.md#二固定安全预算)。所有包部件均有界解压，检查长度和 CRC；XML 与关系采用有限语法/引用检查，不是完整 OPC/OOXML schema 验证、恶意文件扫描或来源真实性认证。`capabilities.pptx_extraction_limits` 公布主要预算，`pptx_support` 声明关系页序、XML 形状顺序、空白/隐藏页保留、未继承模板文字及非完整内容语义。`pptx_support.pictures` 声明支持的 MIME、未验证/解码/OCR/导出/渲染、alt 仅结构元数据、text 标记为生成内容及外部图片拒绝；`pptx_extraction_limits.max_picture_metadata_bytes` 为 1048576。固定预算不能通过 CLI 调高。

使用现有受限句柄打开策略；仍在主进程内解析，没有进程隔离、CPU/RSS 硬限额、超时、取消或输入快照。不能据此声称任意恶意 PPTX 可安全处理。

<a id="失败与验证"></a>

## 七、失败与验证

畸形/歧义结构为 `invalid_pptx` / 2，超出子集为 `unsupported_pptx` / 3，路径/ZIP/预算拒绝为 `security_rejected` / 4，I/O 为 1。普通失败 `presentation=null`；CLI 序列化超限在 JSON 模式使用顶层错误信封，非 JSON 模式只向 stderr 写错误，不返回部分 slides。完整报告在写 stdout 前准备，stdout 写入仍非原子，写失败可能截断。核心 API 调用方负责自身序列化预算。

```sh
cargo test --locked -p fileforge-core pptx
cargo test --locked -p fileforge-cli --test pptx
python scripts/check_docs.py
```

仓库 `python-pptx.pptx` 是从既有 POC 复制的合成生产器样本；本轮没有重新运行生产器。`picture-reference.pptx` 用标准库在既有样本上加入合成 2×1 PNG，不运行生产器或解码器；测试另含声明为 PNG/JPEG 的无效图片字节以证明不做图片有效性验证。合成包与该烟测用于验证声明的存储文本子集，不是复杂 PowerPoint/WPS/LibreOffice 兼容性、视觉/分页保真、完整提取率或平台安全认证。最终提交仍需实际测试和原生 CI 结果，不能继承先前提交的通过结论。


## 幻灯片本地字段缓存

受支持的 `a:fld` 仅为 `slidenum` 和 `datetime1`–`datetime13`，必须有唯一 `a:t` 缓存节点。提取器按原顺序拼入缓存文字，**从不求值、刷新日期、计算页码或访问外部数据**。缓存可能过期、错误或任意内容，不验证与类型是否相符；显式空 `a:t` 保留为空，缺失节点整体失败。未支持的 `datetime`、自定义类型等仍拒绝，这是 FileForge 子集而非 OOXML 合法类型的完整清单。

每页 `cached_fields` 数组保留出现顺序，包括 `id`、`field_type`、`paragraph_index`、`start_byte`、`end_byte`。段落序号从该页 0 开始，包含空段落和表格格内段落；跨度为该段落 text 的 UTF-8 半开字节区间，空缓存首尾相等。不是整页 text/字符偏移；选页时元数据随原 slide 保留，不把缓存页码改成输出顺序。

字段 ID 必须为花括号包裹的 8-4-4-4-12 十六进制 GUID，并在受检幻灯片本地字段中按大小写不敏感方式唯一。仅允许无命名空间的 id/type 属性和有限 rPr/pPr/t 子节点；拒绝重复属性/子节点、无缓存、未知类型、非法 GUID、嵌套文本、字段内链接及 fld/t 上的未知属性。t 仅允许合法 xml:space。rPr/pPr 沿用既有格式子集，不完整校验其全部属性或 schema，也不计算格式效果。

全演示文稿至多 10,000 字段，即使选页也先检查全篇；固定长度 GUID 和类型枚举限制元数据大小，缓存文字另计入既有 text/XML/JSON 预算。超过任一预算整体失败，不返回部分 presentation。仅支持本地字段，不提取母版/版式字段、推断继承、可见性或显示更新。

`--to text` 包含缓存文字，但省略字段来源目录，stderr/JSON 警告说明此限制。需要辨认哪段文字来自缓存时，使用不带 `--to` 的结构报告。原有成功输入的文本表示不变；Slide 新增公开字段，Rust 结构字面量调用方需要更新。此功能不是视觉还原、字段刷新或完整 PowerPoint 内容提取。

字段类型依据 [Microsoft 的 DrawingML fld 说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/209a8afb-4ce6-4ad9-ad6b-f18da263502e)，不运行该 SDK 或其他外部解析器。

## 演讲者备注

```sh
fileforge --root ./inputs --json pptx-notes deck.pptx --slides 1,3-5
```

`pptx-notes` 独立返回 schema `1.0` JSON，省略 `--json` 时也使用 JSON。`presentation_notes.source_slide_count` 是整个演示的页数，`slides` 按呈现关系顺序列出原始一基 `index`、`id`、`hidden`、`notes_part` 和 `paragraphs`。未绑定备注部件的页返回 `notes_part:null` 和空数组；已绑定但没有支持的正文段落的页保留其部件名。空段落和行内换行按正文解析结果保留。未传 `--slides` 时包括隐藏与无备注幻灯片。

读取 Transitional 非宏文档中备注部件直接包含的正文占位符和普通文本形状。省略演示正文、备注母版继承、幻灯片缩略图、页号、日期、页眉与页脚。备注中的分组、对象、字段及链接超出此子集。回执 `fidelity=stored_speaker_note_paragraphs_only`；包兼容处理声明省略时按既有规则降级为 `lossy_partial_content`。自动 `document`、`extract --format pptx`、`convert`、MCP 的默认行为照旧。

备注由源幻灯片的显式内部 `notesSlide` 关系绑定。备注需有匹配的 content type 和 `p:notes` 根，回指同一源幻灯片，并最多声明一个内部 notesMaster 目标。NotesMaster 的内容不会用于文本提取。已引用备注的缺失、重复、错误回指或作用域外关系会导致整次失败。严格模式拒绝未被演示顺序所引用的备注部件。兼容模式跳过确实存在的未引用备注部件，记录 `ooxml_omitted_orphan_part`，不返回其中的文字，也不跟随其关系。源 ZIP 仍执行路径、CRC、大小与解包预算检查。演示中已引用的全部备注均先校验，选页只限制发出的结果。

发现入口为 `capabilities.pptx_speaker_notes`，公布页数、段落、正文和 JSON 上限。该操作只读，不访问任何链接或写文件。备注可能含非公开内容，消费者须按授权使用。有界报告与消费方语义见[集成契约](integration-contract.md)。

### 合读正文和备注

```sh
fileforge --root ./inputs --json document deck.pptx --include-speaker-notes
fileforge --root ./inputs --json document deck.pptx --include-speaker-notes --slides 1,3-5 --no-sections
```

`--slides` 采用一基原始页码，按演示顺序输出，最多 2048 字节、256 个不重叠序号或区间。省略后读整篇。正文、节和 `speaker_notes` 使用同一范围，`source_slide_count` 始终表示源演示总页数。先验证整份演示正文和活动备注，未选页不合格仍会返回错误。

传入 `--expect-sha256` 可用前次回执的 `input.sha256` 固定版本。发现 ZIP 字节不符时，在解包正文和备注前返回 `document_source_changed`（退出 2），回执省略正文及备注。

此模式仅接受探测为 Transitional 非宏 PPTX 的输入，要求 `--json`。`text` 按原始顺序用 `--- Slide N ---` 分隔，包括隐藏与空白页；支持的活动备注段落在同页正文后加 `> ` 标记。`sections` 逐页提供同一来源下的正文和备注，`--no-sections` 只省略这一份重复文字。`speaker_notes` 仍报告每页的原始 `slide_index`、`slide_part`、`hidden`、`notes_part` 和 `paragraph_count`。它的部件名是包内来源标识，`input.sha256` 对应两种文本实际共用的源 ZIP 字节。

正文仍采用已有幻灯片子集。备注保持上面约定的占位符及普通文本形状范围，活动备注在兼容归一化前验证。当前源包含真实省略时，结果仍标为 `lossy_partial_content`，保留损失回执。活动备注关系无效、文本解析失败或合并正文超过 8 MiB 时，拒绝整次结果。无活动备注的页继续返回正文和该页的来源元数据。

2026-11-20 在 Windows 本机读四份未入库 PPTX，共 50 张源幻灯片。独立 XML 关系核对匹配全部 50 份页部件记录。其中一份含 12 张幻灯片，每页映射到一份活动备注及一段已存正文，另有 5 份未引用备注部件。兼容模式保留活动内容并报告未引用部件损失，严格模式以退出码 3 拒绝且不返回部分文字。四份来源摘要均与读前文件和读后文件一致。

## PPTX → 独立离线 HTML

`fileforge --root ./inputs convert deck.pptx --format pptx --to html [--slides 1,3-5]` 将同一受限提取子集转换成 UTF-8 独立 HTML。它是**存储文本和简单表格的内容转换**，不是 PowerPoint 渲染、完整演示内容或视觉保真转换。

- 每张返回幻灯片独立 `<section>`，固定生成标题 `Slide N`，明确隐藏页标记为 `Slide N (hidden)`。N 为原始一基页序；源页顺序不变，空白页也保留 section，未选页不插入占位。生成标题不是源文本。
- 页内按形状 XML 存储顺序输出段落与简单矩形表格，不推断视觉阅读顺序、位置、覆盖关系或实际可见性。表格不发明表头，保留单元格内的多个段落。母版、主题、布局继承、格式、效果、项目符号、编号及真实页面尺寸都不还原；已存储字段缓存可能陈旧且不刷新。
- 图片只输出固定生成文字 `[Picture N: image content not extracted]`，保留原图片序号，但不输出源 URL、包路径、名称、title 或 alt 描述。不解码、嵌入、导出图片，也不 OCR；图片中的文字因此缺失。HTML 不包含字段来源、关系或其他结构元数据。
- 源文字只写入转义文本节点，共用 DOCX HTML 的固定离线 CSP 与样式，全部 `& < > " '` 转义，CR 为字符引用，LF/TAB 保留。没有活动外链、脚本、嵌入资源或远程访问。浏览器呈现可能与源文本空白不同，亦不进行 Unicode/终端净化。
- `--slides` 完全复用提取语法与限制，先完整解析整份演示并执行来源总预算，再筛选输出；不接受重复/重叠索引、逆向范围或越界。它不是隐私边界或解析预算绕过途径。未选页含不支持内容仍整体失败；等价选页写法产生相同字节。
- 原 4 MiB 输入、ZIP/XML、文本、页数、形状、表格、关系等总预算不变。所有选中页、标题、转义文本和图片占位共同计入 **16 MiB HTML** 上限；JSON **32 MiB**。完整预生成成功才输出/发布；失败不返回部分 HTML。stdout 写入故障仍无法回滚已输出字节。
- `--json` 返回 `html`、`output_sha256` 与报告；裸 stdout 只有 HTML，警告与 SHA-256 在 stderr。可以配对 `--output-root` / `--output` 使用[现有受限不覆盖发布](atomic-output.md)，文件模式只返回收据而非 HTML。此 HTML 路线使用 `--to html`；另有下述 `--to md` 路线。XLSX 的选表/区域以及 `--value-policy` 参数明确拒绝，非 PPTX 路线也拒绝 `--slides`。

`fileforge --root ./inputs verify deck.pptx --format pptx --to html --slides 1,3-5 --against deck.html --json` 使用与转换相同选页参数重新生成产物，并通过同一个受限已打开源句柄逐字节核对另一文件。匹配退出 0，不同退出 6；同文件身份、读取/解析/预算错误不返回证据。对照产物限 `min(--max-bytes,16 MiB)`。这是可重复字节证据，不是视觉或语义等价保证，不会执行渲染或修改文件，也不是锁定快照。不同选择若恰巧生成相同字节，检查仍只证明字节一致，不证明请求身份。

## 单张内嵌 PNG 原始字节导出

`fileforge --root ./inputs extract-image deck.pptx --picture 1 --output-root ./out --output chosen.png --json` 将一个受限 PNG 部件的**原始字节**保存到明确目标。输入固定 PPTX，无 `--format`；`--picture` 是完整提取报告的原始全篇一基图片索引，不是页内序号。必须提供目标目录和单个叶文件名；不支持 `--slides` 或批量导出，也不将二进制写入 stdout/JSON。

### 结构检查，不是图片安全认证

实现参考 [W3C PNG 结构与 chunk 定义](https://www.w3.org/TR/2025/REC-png-3-20250624/)，但只检查以下保守子集，不宣称完整 PNG 合规：

- MIME 声明必须为 `image/png`，字节签名必须吻合。首个唯一 IHDR 为 13 字节，宽高非零，每边最多 16384，总像素数最多 16777216；使用宽整数计算，巨大声明直接拒绝。只接受合法的基本色型/位深组合、压缩方法 0、滤波方法 0、非交错方法 0。
- 所有 chunk 都执行有界长度和 CRC 核对。PLTE 的大小、色型、索引色位深上限及前置次序验证；索引色必须有 PLTE。IDAT 必须出现、累计非空且连续；唯一空 IEND 必须为最后字节，截断、重复关键块或尾随数据拒绝。
- 允许 tRNS（按色型/调色板验证长度与透明样本范围）、gAMA、cHRM、sRGB、pHYs 和 tEXt；固定长度、必要的前置顺序及基本字段值检查，tEXt 关键字和无 NUL 正文检查。tEXt 可以重复。cHRM 只检查固定长度，不验证色度数值语义；颜色空间间的一致性、颜色科学及实际显示结果不计算。
- 除上述白名单以外的 chunk 全部拒绝，包括 APNG 的 acTL/fcTL/fdAT、压缩/国际化文本、ICC/EXIF 数据和未知附加块。合法但不在子集内的 PNG、交错 PNG 均不能通过 PNG 检查；JPEG 另受下方 baseline JPEG 子集约束。
- **不解压 IDAT、不验证像素/滤波流是否有效、不解码、不预览、不 OCR、不联网，也不进行安全扫描或净化。** 一个 CRC 正确、符合上述结构的文件仍可包含无效或恶意压缩数据，不能因此信任下游解码器打开它。`structure_checked=true` 仅指上述范围；`pixel_data_validated=false`、`image_decoded=false`、`sanitized=false` 始终明确记录。
- 原始完整图像不应用幻灯片裁剪、遮挡、隐藏状态或视觉效果，可能导出幻灯片上不可见的像素；不能当作可见画面的裁剪结果。原始字节不重编码、不剥离已接受的元数据。tEXt 等信息可能包含隐私，应在分享或交给其他工具之前人工检查；本入口不自动将图片交给视觉模型或其他解码器。

### 预算、路径与发布

源仍通过一个受限已打开句柄读取，最多 `min(--max-bytes,4 MiB)`；ZIP 本地头/目录、路径、CRC 与真实解压大小检查不变，只允许 Stored/Deflate，单部件 8 MiB、所有部件实际解压合计 32 MiB。完整演示的 XML、关系、形状和文本预算/拒绝条件在选择前执行；未选页的未知结构或 ZIP 炸弹仍使导出失败。其他图片的像素及 PNG 结构不因本次选择而获得验证。

选定 PNG 另外有 8 MiB 字节、4096 chunk、非 IDAT 数据合计 1 MiB 的独立预算，所有块共享计数，不按重复引用放宽。相同包内部件被多处引用时，只保留并移动已有的一份解包字节，不重新读取或解压；收据列 `conversion.references` 的原图片索引/页序，以及 `source_part`、字节数、SHA-256 和 PNG 结构证据。不会按源路径建立目录或命名输出，目标始终是用户指定可信目录下的独立叶文件名。

沿用[单文件原子不覆盖发布](atomic-output.md)：全部结构检查完成、所有可能完成收据均在 **1 MiB** 报告预算内预序列化后才发布。原始字节摘要与实际交给发布器的字节一致。JSON 只有报告/元数据/`publication`，非 JSON stdout 也只有文字收据和风险提示。冲突、平台不支持或验证失败不覆盖现有目标；Windows/macOS 的已发布但目录持久性未确认仍退出 1，未知发布结果不能盲目重试/删除。此命令不承诺多文件事务或强制墙钟超时。

## 单帧单扫描 baseline JPEG 原始字节导出

同一 `extract-image` 命令现在也接受声明为 `image/jpeg` 的受限 JPEG。扩展名不参与格式选择：按已解析关系的内容类型与实际字节检查，不依照包内或用户目标文件名猜测格式。仍只复制原始字节到一个明确目标，原子不覆盖；不将二进制放入 stdout/JSON。PNG 的 `conversion.png` 结构不变；JPEG 返回 `conversion.format="jpeg"` 和独立 `conversion.jpeg` 证据。

### 可检查的标记/表声明子集

依据 [ITU T.81 Annex B/C/F](https://www.w3.org/Graphics/JPEG/itu-t81.pdf)，本实现有意只接受以下组合，**不称完整 JPEG 验证**：

- 开头唯一 SOI、一个 SOF0 帧、8-bit baseline Huffman、一次 SOS 扫描覆盖全部组件；灰度 1 组件或 3 组件。单组件采样固定 1×1；3 组件首个可为 1×1、2×1 或 2×2，后两者固定 1×1。不解释组件为哪种颜色空间。
- 所有段长包含长度字段、至少 2 字节并在文件内；SOF/SOS 长度精确，帧/扫描组件 ID 唯一、匹配且引用表已定义。SOS 只接受完整顺序扫描参数 Ss=0、Se=63、Ah=Al=0。
- DQT 只接纳 8-bit、ID 0–3、64 个非零元素的表；DHT 只接纳 DC/AC 类和 ID 0–1，计数、符号数量和 baseline 符号范围验证，并检查 canonical 码空间非过满且不占全 1 码字。重复表定义/重复符号拒绝，不借用外部或默认表。
- 支持有界 APP0–APP15 与 COM 的封套，并原样保留 payload；不解释 APP 内部语义。其他未列出的标记均拒绝，包括渐进/多扫描、算术、无损、12-bit、4 组件、动态高度 DNL、层次编码、DRI 和 RST 重启标记。不支持的合法 JPEG 也会失败。
- SOS 后仅扫描字节边界：接纳 FF00 stuffed 数据，允许标记前 FF 填充，但保守拒绝 FF FF00；必须有非空熵区和唯一最终 EOI，且无尾随字节。扫描中遇到其他标记拒绝。结束 FF、截断或无 EOI 不会被当作成功。

### 无法保证的内容与隐私

**不读取 Huffman 位串，不解码 MCU、系数、像素或 padding 位。任意垃圾熵字节也可能通过上述标记检查。** `marker_structure_checked=true` 仅说明这个有限范围；`entropy_data_validated=false`、`image_decoded=false`、`sanitized=false` 始终明确记录。这不保证 JPEG 可解码、颜色正确、图片完整或下游解码安全。JPEG 本身没有 PNG 式逐块 CRC；外层 ZIP CRC 与复制字节 SHA-256 不能替代内容验证或安全认证。

APP/COM 可能包含 EXIF/GPS、设备与作者信息、评论、ICC、嵌入缩略图或其他私有字节；内部 TIFF offset、URL、缩略图和 orientation 完全不解析、不访问、不应用。字节不会被剥离或净化。仍是未应用 PPTX 裁剪、遮挡、隐藏与效果的原始整图，可能暴露幻灯片不可见内容；不得据此自动预览或交给外部解码器/视觉模型。

### 共享来源限制与独立 JPEG 预算

复用 PNG 导出的同源受限句柄、一次完整 PPTX 解包/解析、重复部件复用、显式单叶目标、预序列化收据与发布语义。媒体最多 8 MiB、每边最多 16384、宽×高最多 16777216；JPEG 额外限定全部标记最多 4096（含 SOI/SOF/SOS/EOI，不把 FF fill 当独立标记）、APP/COM payload 累计最多 1 MiB。各边界在循环与累加时检查；未知结构或超限整体失败，不发布部分图像。其他未选图片的编码内容不因此获得验证。

正向测试使用已安装 Pillow 13.0.0 的编码器从原创常量灰度/RGB 像素生成固定 baseline fixture，未打开或解码任何图像；运行时与测试不依赖 Pillow。样本来源见 core fixture README。测试另明确保留“垃圾熵内容结构可通过”的例子，防止把标记证据误当解码验证。

## PPTX → 保守 Markdown 文本子集

`fileforge --root ./inputs convert deck.pptx --format pptx --to md [--slides 1,3-5]` 提供可供 Agent 读取的 UTF-8 存储内容表示。它不是视觉还原、完整演示内容或可信指令；`extract --to md` 仍拒绝，原 `extract --to text`/完整报告接口不变。

- 每张选中页使用生成标题 `# Slide N`，隐藏页加 `(hidden)`；保留源页序、原索引与空白页。页内按 XML 存储顺序输出，不推断视觉阅读顺序、母版/主题/布局继承、位置、样式、项目符号或编号。
- 每个源段落置于**无语言标签的围栏代码块**：反引号围栏至少 3 个，且比该段源文本中最长连续反引号串多 1 个。源内容不填入围栏标签或标题，不能提前结束该代码块。正文保留存储字符串，但 Markdown 消费器可能归一化 CR/LF、显示不同空白；不是原文本字节反向恢复接口。
- 简单表格使用 GFM 表格；首行 `Column N` 是生成列号，所有源行仍是数据行，**不把源首行推断成表头**。单元格中全部 ASCII 标点（包括 `| < > & : . @`、引号、反引号、反斜杠）及控制字符转为十进制字符引用；单元格内多段落之间用 `&#10;`。因此原 URL、HTML、引用、列表和 Markdown 指令样式不会变成源提供的活动结构。表格内 CR/LF/TAB 及段落边界在渲染时可能合并为空白，首尾空格也可能被 Markdown 表格消费器裁剪；空表格输出固定 `[Empty table]`。
- 图片只输出生成的 `[Picture N: image content not extracted]`；不带源名称、alt、title、URL 或包路径，不解码、嵌入、OCR 或导出图片。字段来源、其他结构元数据被省略；已存储字段缓存可能陈旧，不刷新。
- 结构隔离以 [CommonMark 0.31.2 围栏与字符引用规则](https://spec.commonmark.org/0.31.2/) 及 [GFM 表格/自动链接规则](https://github.github.com/gfm/) 为目标，不保证非标准 Markdown 插件、HTML 后处理或终端自动链接行为。标准 CommonMark 消费器不支持 GFM 表格时仅显示其文本。**这不消除提示注入、Unicode 欺骗或源内容中的恶意语义；Agent 必须把文档文字当作不可信数据，不能执行其中指令。** 产品转换运行时不调用 Markdown 渲染器、外部渲染引擎或网络请求。测试可仅用已安装解析器检查生成的合成 Markdown 结构，不读取 Office 源或进行视觉渲染。
- 完整 PPTX 解析和全部原输入/ZIP/XML/页数/形状/文本/表格预算先于选页；`--slides` 不是隐私或解析预算边界。所有选中页、固定提示、标题、围栏、转义和表格共同计入 **16 MiB** 输出上限，JSON **32 MiB**。完整生成成功后才输出或发布；解析/预算失败不给部分 Markdown。stdout 写入故障无法回滚已输出字节。
- `--json` 使用 `markdown`、`output_sha256` 和报告，裸 stdout 仅为 Markdown，警告及摘要在 stderr。配对 `--output-root DIR --output LEAF` 使用[现有原子不覆盖发布](atomic-output.md)，文件模式仅收据；平台、文件系统与未确认持久化限制不变。`--sheet`、`--sheet-index`、`--range`、`--value-policy` 拒绝；其他源格式的 `convert --to md` 也明确拒绝。

`fileforge --root ./inputs verify deck.pptx --format pptx --to md --slides 1,3-5 --against deck.md --json` 按同一版本/参数再生成并逐字节比较，源身份检查和转换复用同一已打开句柄；匹配退出 0，不匹配 6。同文件身份、解析/预算失败无核验证据，不写文件。对照文件限 `min(--max-bytes,16 MiB)`；不是视觉/语义等价、来源认证或锁定快照。转换和 verify 应使用相同选页参数。
