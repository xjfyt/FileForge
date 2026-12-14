# 有界 XLSX 结构化提取

CLI 默认使用 OOXML `lossy` 兼容策略；库的 `Policy::new()` 默认 `strict`。下文未特别注明的 4 MiB 输入、8 MiB 单部件和 32 MiB 解压预算描述严格模式；兼容模式分别为 64 MiB、32 MiB、128 MiB，仍受 `--max-bytes` 和 XML/文本/结构预算限制。实际发生兼容省略时，所有表示与图片导出保留 `lossy_partial_content` 和逐项 `losses`。常规范围说明在 `notices`，实际风险仍在 `warnings`。参见[兼容策略](ooxml-compatibility.md)与[诊断分类](integration-contract.md#诊断分类与消费方迁移)。

`extract <input> --format xlsx` 读取一个受限的 Transitional XLSX 子集，将已存储的工作表单元格返回到 stdout。它不是转换、计算、渲染或完整 OOXML 验证器。必须显式指定格式；扩展名不参与判断。`inspect` 仍只做 ZIP 元数据与家族候选探测，不会调用此提取器。

另有独立的[XLSX → CSV/TSV/HTML 转换命令](xlsx-table-conversion.md)，要求选定一张表并生成有界矩形，使用缓存而非公式。本文 `extract` 的稀疏输出与预算保持不变。

**准入策略**：CLI 默认 `--ooxml-compatibility lossy`，可省略不含单元格文本的扩展/元数据与悬挂的显示样式元数据，并把外部超链接关系保留为惰性目标；所有省略写入 `report.losses` 并降级 `fidelity=lossy_partial_content`。输入不以 ZIP 本地头开始时返回 `ooxml_container_mismatch`（扩展名不决定容器）。`--ooxml-compatibility strict` 保持历史严格子集。完整契约见 [OOXML 兼容策略](ooxml-compatibility.md)。

<a id="使用与报告"></a>

## 一、使用与报告

```sh
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract book.xlsx --format xlsx
cargo run --locked -p fileforge-cli -- --root /path/to/files --max-bytes 1048576 extract book.xlsx --format xlsx
```

输入通过同一 `Policy` 安全打开普通文件。不会创建、覆盖或删除文件，不访问外部关系目标，不执行宏。JSON 报告沿用基础字段，增加 `workbook`；成功时 `engine=fileforge-xlsx-subset`、`input.detected_format=ooxml_spreadsheet`、`input.evidence=bounded_transitional_xlsx_subset_parse`、`fidelity=structured_data_only`，并附带 `xlsx_subset` 能力说明（`notices`），`outputs=[]`。

`workbook` 包含：

- `format: "xlsx"`、`calculation_performed: false`、`cached_values_freshness: "unknown"`。
- `date_system: "1900"` 或 `"1904"`，只记录工作簿日期系统，不把数值转换为日期。
- `sheets` 按工作簿顺序排列，含 `name`、`visibility`（`visible` / `hidden` / `veryHidden`）、包内 `part` 路径与 `cells`。
- 单元格含一基 `row`、`column`、可空的 `style_index`、`formula` 和 `value`，按坐标排序。保留显式空单元格；缺失的行或格不补齐。坐标范围为行 1–1048576、列 1–16384，巨大的 dimension 声明不会触发矩形分配。

`value` 为 null，或 `{"type": ..., "value": ...}`：

| type | value 与保留规则 |
| --- | --- |
| `string` | 字符串；支持 inline/shared strings 与文本缓存，连接富文本片段，解码 XML 实体和 OOXML `_xHHHH_` 转义；不保留富文本样式 |
| `number` | 原存储数值的字符串，如 `"001.00"`；要求有限数值，不转换为 JSON number，也不按样式格式化 |
| `boolean` | JSON boolean，来自 `0` / `1` |
| `error` | 原存储错误字符串，不计算或验证全部 Excel 错误枚举 |
| `date` | `t="d"` 的原存储日期字符串，不验证完整日期语义或时区 |

**显式空白单元格和空字符串不同。** `t="inlineStr"` 但没有 `<is>` 的单元格仅在没有文本或只有 XML 空白（空格、TAB、CR、LF）时视为已存储的空白单元格，保留坐标和样式索引，`value=null`；这是 openpyxl/pandas 导出的常见表示。裸 NBSP、U+2028 等其他文本仍拒绝。有 `<is/>` 或 `<is><t/></is>` 则保留为 `string` 类型的空字符串；真实单空格字符串 `<is><t xml:space="preserve"> </t></is>` 保留为 `" "`。选区保持此区别，CSV/TSV/HTML/Markdown 表格转换均将非公式单元格的这些空值渲染为空字段，`verify` 按同一转换规则比较字节。inlineStr 与 `<v>` 或公式混用仍拒绝，完整工作簿检查及各项预算不变。

**单元格结构性文本采用失败关闭检查。** `<c>` 及字符串包装 `<is>`、`<si>`、`<r>` 的直接文本只允许 XML 空白（空格、TAB、CR、LF）。裸 NBSP、U+2028 等其他文本，包括实体或 CDATA 写法，返回 `invalid_xlsx`，不再静默丢弃；未选区域或隐藏工作表也不能绕过检查。这是对旧版错误接纳输入的兼容性收紧，旧版成功不代表输入结构有效。`<t>`、`<v>`、`<f>` 中的实际文字仍按原规则保留；富文本子元素白名单、既有 phonetic/扩展支持范围和全部预算不变。本次检查仅覆盖上述 XLSX 单元格与字符串包装，不改变共用 XML/包元数据检查或 DOCX/PPTX 行为。

**公式文本与缓存值分开保留。** `formula` 是普通公式或共享/数组锚点的原 `<f>` 文本，不加 `=`，不校验公式语法、不执行。`value` 是文件内已有缓存，可能过期；缺少 `<v>` 或空数值 `<v/>` 返回 null，不补成 0。文本缓存 `<v></v>` 可返回空字符串，和缺失缓存不同。示例：

```json
{"row":1,"column":2,"style_index":null,"formula":"1+1","value":{"type":"number","value":"2"}}
```

没有 `--json` 时，先输出工作表数量、缓存警告及共享/数组成员说明，再输出转义后的 workbook JSON，避免单元格控制字符直接影响终端。自动化应使用 `--json`。成功不证明缓存新鲜、有效显示样式已解析、业务 schema 满足要求或工作簿能在 Excel 中完整打开。

## 定义名称目录

```sh
fileforge --root ./inputs office-inventory book.xlsx --format xlsx --include-defined-names
```

此显式选项输出 JSON，增加 `office_inventory.defined_names`。每条记录包含 `name`、`expression`、`local_sheet_index` 和 `hidden`，按工作簿声明顺序排列。`local_sheet_index:null` 代表工作簿作用域，否则为 `sheets` 的**一基源顺序**，由 XML 的零基 `localSheetId` 映射，与 `sheetId` 无关。`hidden` 保留 `true`、`false` 和未声明 `null`；同一名称可保留在多个作用域。工作簿缺少该集合时，显式请求得到空数组。普通目录请求省略此字段。参见 [Microsoft 对定义名称作用域的说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/16c3c118-f358-493d-a99f-4c85ca834c00)。

只读取工作簿 XML 的声明。`expression` 是 XML 解码后的存储文字，可含范围、公式、常量、空字符串或外部引用。其他属性和关联对象超出此表示。不会执行公式或宏、跟随引用、打开工作表负载，按名称选区使用下述独立提取参数。该选项只适用于 XLSX；与 `--format pptx` 组合返回 `invalid_arguments`。

集合、条目及作用域解析失败时不返回部分记录。最多 512 条，名称最多 1024 UTF-8 字节，每条表达式最多 16 KiB，所有名称和表达式累计最多 64 KiB，并受目录 JSON 的 128 KiB 上限约束。超过预算返回 `security_rejected`。能力查询在 `capabilities.office_inventory.xlsx_defined_names` 报告限额和读取范围。

<a id="工作表与区域选择"></a>

## 二、工作表与区域选择

```sh
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract book.xlsx --format xlsx --sheet '销售 明细' --range A1:D20
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract book.xlsx --format xlsx --sheet-index 2
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract book.xlsx --format xlsx --range B2:C10
```

`--sheet`、`--sheet-index`、`--range` 仅供 `--format xlsx` 使用；用于 CSV/TSV/DOCX 时参数拒绝，不忽略选项。`--sheet` 与 `--sheet-index` 互斥，均可与 `--range` 组合。

选择只过滤返回的稀疏单元格，不改变解析范围。先在原有输入、解压、XML、单元格和文本预算下解析并检查**整个工作簿**，再过滤；未选工作表中的错误、外部关系、无效样式或超预算仍会使提取失败。输出 16 MiB 限额在过滤后对实际返回报告应用，不能借选择绕过核心解析预算。

工作表名称精确匹配解码后的名称，区分大小写；索引为工作簿顺序的一基索引，包括隐藏工作表。名称与索引不能同时指定。区域只支持大写 `A1` 或 `A1:B2`，端点包含在内，保持原始一基坐标；不支持 `$A$1`、`Sheet!A1`、整行/整列、逗号多区域或反向/越界范围。只给区域时对全部工作表应用相同过滤，只选工作表时保留该表全部显式单元格。

合法但没有显式单元格的区域返回成功、零格，不补空白格或按区域面积分配。不存在的名称为 `xlsx_sheet_not_found/2`，无效索引/区域为 `invalid_xlsx_selection/2`；失败不返回部分工作簿。因先解析整个文件，输入本身的失败可能先于选择错误报告。

使用选择时输出 `workbook.selection`：

- `requested_sheet` 为 null、`{"by":"name","value":"表名"}` 或 `{"by":"index","value":2}`；`range` 为 null 或一基、两端包含的 `CellRange`。
- `source_sheet_count` / `source_cell_count` 为过滤前全工作簿工作表数与显式单元格数。
- `returned_sheet_count` / `returned_cell_count` 为返回数量；`formula_anchor_count` 单独计算下面的锚点上下文，不计入返回单元格数。
- `parsing_scope="entire_workbook"`，`metadata_scope="entire_selected_sheets_and_workbook_number_formats"`。未启用任何选择时省略 `selection`，保持原提取行为。

选中共享跟随格或数组成员，而其锚点位于区域外时，在该工作表可选 `formula_anchors` 中返回最小上下文：`row`、`column`、原 `formula`、`formula_metadata`、`outside_selected_range:true`。同一锚点去重，按坐标顺序排列；无外部锚点时省略此字段。**不复制锚点的缓存值或 style_index**，也不把锚点放进 `cells`、翻译公式、计算依赖或追踪任意跨格引用。

**选择不是隐私或脱敏边界。** 所选工作表的 `merged_ranges`、`array_formulas` 与工作簿数字格式声明完整保留，不裁剪到区域；公式锚点文本/范围、工作表信息和数量摘要可能涉及区域外数据。若要分享仅限区域的内容，调用方必须另外审查和处理这些元数据，不能把选择参数当作访问控制。

`capabilities.xlsx_selection` 声明名称精确区分大小写、一基索引、大写 A1 范围、无工作表时应用全部表、`parsing_scope=entire_workbook`、`privacy_boundary=false`，以及区域外锚点 `formula_only_no_values_or_styles`。

### 按定义名称选取静态区域

```sh
fileforge --root ./inputs --json extract book.xlsx --format xlsx --name Amounts
fileforge --root ./inputs --json extract book.xlsx --format xlsx --name Amounts --sheet '销售 明细'
fileforge --root ./inputs --json extract book.xlsx --format xlsx --name Amounts --expect-sha256 "$SOURCE_SHA256"
```

定义名称区分大小写，按存储名称精确匹配。没有表选择时，该名称须在工作簿及全部表作用域中唯一。有 `--sheet` 或 `--sheet-index` 时，先在指定表的局部作用域匹配，再查工作簿作用域，并要求最终引用同一张表。选定作用域中的重复声明返回歧义。`--name` 和显式 `--range` 互斥。

只接受单个本地工作表上的静态 A1 单元格或矩形，包括 `$` 锚定及可选的一个前导 `=`。表名可以用单引号包裹，单引号以 `''` 转义。选区边界用既有 A1 范围校验。公式求值、外部工作簿、跨表区域、联合区域、整行整列和无法解析的目标均返回 `xlsx_defined_name_unsupported`，退出 3。找不到名称或有歧义分别返回 `xlsx_defined_name_not_found` 或 `xlsx_defined_name_ambiguous`，退出 2。失败不返回部分工作簿。

成功报告 `workbook.selection.defined_name` 增加 `requested_name`、`local_sheet_index`（一基，`null` 代表工作簿作用域）、`resolved_sheet_index`（一基）。`workbook.selection.range` 仍是解析后的包含两端坐标。源工作簿继续全量校验，按定义名称选区只过滤输出，沿用稀疏格、样式和公式锚点边界。不会回退到全表或扩大读取范围。机器发现入口为 `capabilities.xlsx_named_range`。

名称提取的 `input.sha256` 与 `input.bytes_hashed` 标识本次实际送入 ZIP 解码器的同一批受限来源字节。可传 64 位十六进制 `--expect-sha256` 绑定原件版本，大小写均可。摘要不匹配时，在 ZIP 校验和解析前返回 `document_source_changed`（退出 2），`workbook` 为 `null`，不返回新版本摘要。超限仍按原输入预算拒绝。该参数只随 `extract --format xlsx --name` 使用，其他提取路线不增加摘要字段。

#### 分页返回名称选区

```sh
fileforge --root ./inputs --json extract book.xlsx --format xlsx --name Amounts --max-cells 100
fileforge --root ./inputs --json extract book.xlsx --format xlsx --name Amounts --max-cells 100 --cell-offset 100 --expect-sha256 "$SOURCE_SHA256"
fileforge --root ./inputs --json extract book.xlsx --format xlsx --name Amounts --max-cells 100 --cell-pages 4 --cell-offset 100 --expect-sha256 "$SOURCE_SHA256"
```

`--max-cells` 启用分页，范围为 1–2000。`--cell-offset` 需要搭配 `--max-cells`，缺省为 0，最大 100000。偏移按整段名称区域中已存储的稀疏单元格计数，顺序为行列升序，缺格不占位置，显式空格计入。续页复用相同名称、省略或固定同一工作表条件和源 SHA-256。回执 `workbook.selection.cell_page` 包含：

| 字段 | 含义 |
| --- | --- |
| `offset` / `max_cells` | 生效的零基偏移与请求页大小 |
| `total_cells` / `returned_cells` | 名称区域中的稀疏格总数与本页实际条数 |
| `next_offset` / `complete` | 下一页起点或 `null`；`complete` 表示已到选区末尾 |

`returned_cell_count` 等于本页条数。`source_cell_count` 仍是整个工作簿的显式单元格数。偏移等于总数返回成功的空末页，超过总数返回 `invalid_xlsx_selection`（退出 2）。分页返回值不携带页外单元格的缓存或样式。返回的共享公式跟随格或数组成员如需页外锚点，会保留仅有公式的锚点上下文，`outside_selected_range` 仍按完整 A1 选区判断。

`--cell-pages` 请求 2–8 个连续页，页数乘以 `--max-cells` 最多为 8000。一次命令读取、哈希及校验整本工作簿一次。`workbook.selection.cell_pages` 依序包含实际返回的页，每项沿用上表字段。`sheets[0].cells` 按原顺序返回这些页的单元格，可按各页的 `returned_cells` 分组。到达选区末尾即停止，起始偏移等于总数时返回一个空末页。续读使用最后一项的 `next_offset` 和同一源 SHA-256。公式锚点按整批返回的单元格判断，整批以外只保留所需的公式上下文。批量回执使用 `cell_pages`，单页回执使用 `cell_page`。

每次调用受完整工作簿校验和 16 MiB JSON 上限约束。能力入口为 `capabilities.xlsx_named_range.cell_pagination`。未传分页参数时省略分页字段。`convert`、`verify`、MCP 及默认提取沿用现有合同。

<a id="共享与数组公式元数据"></a>

## 三、共享与数组公式元数据

只保留声明与已有缓存，不展开共享公式引用、不计算数组结果，也不补齐范围内缺失的单元格。**`formula=null` 不再足以判断该格不是公式格：还须检查 `formula_metadata`。** 普通公式和不属于上述范围的字面值格省略此字段。

`formula_metadata` 以 `kind` 区分：

| kind | 其他字段 | 含义 |
| --- | --- | --- |
| `shared_anchor` | `shared_index`、`range` | 共享组锚点；本格 `formula` 保留非空公式文本 |
| `shared_follower` | `shared_index`、`anchor_row`、`anchor_column`、`anchor_precedes_follower` | `anchor_precedes_follower` 记录锚点是否在原工作表 XML 中先于此格出现，和返回的坐标排序无关。`formula=null`。 |
| `array_anchor` | `range` | 数组公式锚点；本格 `formula` 保留非空公式文本 |
| `array_member` | `anchor_row`、`anchor_column` | 数组范围内已有的非锚点单元格，含显式空格；`formula=null`，缓存按原值保留 |

`range` 为一基、两端包含的 `{start_row, start_column, end_row, end_column}`，不是展开后的格列表。含数组公式的工作表另有 `array_formulas` 数组，每项为 `{anchor_row, anchor_column, range}`，按锚点坐标排序；没有数组公式时省略此字段。该范围仍能描述未出现在 `cells` 中的数组成员。

共享锚点要求 `si`、合法 `ref` 和非空文本，且自身位于范围内；跟随格要求相同 `si`、空公式文本且无 `ref`。组 ID 只在各工作表内有效，允许跟随格先于锚点出现在 XML 中；全表读完后解析其锚点。缺失/重复锚点或范围外跟随格拒绝。范围内没有共享公式标记的普通格不会自动变为跟随格。

数组锚点要求非空文本、合法 `ref`，位于范围左上角，且不能带 `si`。拒绝数组范围互相重叠，或数组非锚点成员带有自己的普通/共享/数组公式。这里只检查已存储的结构关联，不验证公式表达式语义、共享范围的完整填充或动态数组计算行为；带 `cm` / `vm` 的现代元数据仍不支持。其他 XLSX 子集限制仍然适用。

例如共享跟随格可返回：

```json
{"row":2,"column":2,"style_index":null,"formula":null,"formula_metadata":{"kind":"shared_follower","shared_index":7,"anchor_row":1,"anchor_column":2,"anchor_precedes_follower":true},"value":{"type":"number","value":"4"}}
```

`capabilities.xlsx_formula_support` 分别声明 `normal=stored_text`、`shared=anchor_text_and_follower_metadata`、`array=anchor_text_range_and_member_metadata`，以及 `translation_performed=false`、`calculation_performed=false`、`cached_values_freshness=unknown`、`data_tables=unsupported`。这些是读取/保留能力，不是公式求值能力。

<a id="合并范围元数据"></a>

## 四、合并范围元数据

工作表有合并范围时输出 `merged_ranges`，没有时省略。数组按 XML 中的声明顺序排列；每项使用同一一基、两端包含的 `CellRange`：

```json
{"start_row":1,"start_column":1,"end_row":2,"end_column":2}
```

上例表示 `A1:B2`。**只报告范围，不填充或重写单元格。** 不把左上角值复制到其他格，不删除已存储的从属格值，不生成范围内缺失的行/格，也不要求左上角单元格实际存在。`cells` 仍表示文件存储的稀疏数据，而非 Excel 显示后的矩形。巨大合并区域只保留四个边界坐标，不按面积分配。

每张工作表最多 1024 个范围，在重叠比较前检查数量。拒绝缺失/畸形 `ref`、反向或越界坐标、重复及相交范围（含共同单元格、完全包含）、多个 `mergeCells` 元素、或声明 `count` 与实际条数不同。相邻且不共享单元格的范围可接受；单格范围和空 `mergeCells count="0"` 也可接受。只验证范围结构，不重现对齐、边框、样式或合并显示效果。

`capabilities.xlsx_merge_support` 声明 `representation=merged_ranges_metadata`、`fills_missing_cells=false`、`alters_stored_cells=false`；`xlsx_extraction_limits.max_merged_ranges_per_sheet` 为 1024。

<a id="数字格式声明元数据"></a>

## 五、数字格式声明元数据

通过唯一的工作簿 styles 关系和对应 content type 读取样式部件，有该部件时输出 `workbook.number_format_metadata`，没有时省略。它包含：

- `interpretation: "declared_only_not_effective"`：只报告声明，不代表该格最终生效的格式。
- `declared_codes_preserved: true` 表示自定义格式保留 OOXML 字符转义解码之前的声明。
- `custom_number_formats` 按声明顺序返回 `id` 和经 XML 与 OOXML 字符转义解码一次的 `code`。仅在 OOXML 解码改变值时附加 `declared_code`，其中保留 XML 解码后、OOXML 解码前的值。
- `cell_formats: [{number_format_id, base_style_index, apply_number_format}]`：按 `cellXfs` 原顺序排列，三个字段均可为 null，缺失不补成默认声明。`apply_number_format` 保留 true、false、缺失三种状态。
- `base_style_count`：`cellStyleXfs` 条数，只报告数量，不输出或合成继承后的基础样式。

单元格原有 `style_index` 是零基 `cell_formats` 索引，不是数字格式 ID；没有显式 `s` 时仍输出 null，但用索引 0 检查边界。存在 `cellXfs` 时拒绝越界索引；没有样式或 `cellXfs` 时仅接受缺失 `s` 或 `s="0"`，不伪造默认样式记录。存在未被关系引用的传统 `xl/styles.xml` 也会拒绝，不按路径猜测补救。

内置数字格式 ID 0–163 只保留 ID，不映射为固定格式代码；自定义 ID 必须至少为 164 且唯一。单元格/基础 `xf` 引用的自定义 ID 必须有声明；单元格 `xfId` 必须指向有效基础记录。检查 `numFmts`、`cellXfs`、`cellStyleXfs` 的声明 count 与实际条数；拒绝重复容器、错误布尔值、未知样式根/xf 直接子元素及无效引用。字体、填充、边框等其他样式内容没有完整语义验证。

**数字格式声明不是显示值，也不是有效样式解析。** 不处理基础样式继承、行/列默认样式、区域设置、条件格式优先级或 `applyNumberFormat` 的有效结果；不将日期序列转日期，不舍入或加货币/百分比符号，不生成 `display_value`。原 `value` 类型与词法值不变，即使声明了日期或数值格式也如此。

每工作簿最多 4096 个 `cellXfs`、4096 个 `cellStyleXfs` 和 1024 个自定义数字格式。每个格式代码最多 65536 UTF-8 字节，`code` 和单独保留的 `declared_code` 都计入与共享字符串、单元格文本及公式共用的 8 MiB 保留文本预算。XML、解压和输出预算仍然适用。

`capabilities.xlsx_number_format_support` 声明 `interpretation=declared_only_not_effective`，且 `effective_format_computed`、`display_rendering_performed`、`date_serial_conversion_performed` 均为 false。`xlsx_extraction_limits` 提供 `max_cell_formats=4096`、`max_base_styles=4096`、`max_custom_number_formats=1024`。

<a id="接受范围与拒绝"></a>

## 六、接受范围与拒绝

- 接受 stored / raw DEFLATE ZIP 条目，以及[标准非 ZIP64 12/16 字节 data descriptor](container-inspection.md#三标准-data-descriptor-子集)；先应用已有有界 ZIP 元数据检查，再对所有条目限制实际解压量，核对实际长度和 CRC。前置 descriptor 检查仅比较元数据字段一致性，这里的 CRC 则由实际解压字节计算。DEFLATE 必须完整结束且不能有尾随压缩字节。
- 只支持传统 `xl/workbook.xml` 位置、Transitional SpreadsheetML 命名空间和普通 XLSX 工作簿 content type。通过包根关系、工作簿关系和 content-type overrides 定位工作表与共享字符串。不凭扩展名认定 XLSX。
- 检查所有 `.rels` 文件的关系目标必须存在且位于包内；拒绝外部关系，包括外部超链接，不联网。检查关系 ID、工作表名称/ID/目标与单元格坐标的重复或歧义。
- 解析部分仅支持 UTF-8 XML 1.0，拒绝 DTD、处理指令、未知实体与未绑定命名空间；支持正常命名空间前缀。要求显式行号和单元格坐标。
- 支持上述受限共享/数组公式元数据，拒绝 data-table 及未知公式类型，以及公式共享字符串缓存；拒绝 `cm` / `vm` 单元格/值元数据。公式不会展开、计算或验证外部引用文本。
- 不支持 Strict OOXML、XLS/XLSB、宏启用包、图表工作表、非传统工作簿位置。继承 ZIP 子集拒绝规则，包括加密、ZIP64、分卷、不符合上述子集的 data descriptor 和危险/歧义路径。合法但超出子集的文件也可能被拒绝。

**只验证提取所需结构，不完整验证 OOXML。** 已知的视图、其他样式元数据、条件格式、数据验证、超链接、表、图形和打印设置等可能被接受但不输出；这些子树和未参与提取的 XML 部件没有完整 schema/语义验证。数字格式声明与索引按上述子集读取/检查，但不解析有效样式，数字日期序列不转日期；命名范围、格式、合并显示效果、图片、图表、表结构和打印排版不会重现。未知或不支持的工作簿/工作表顶层元素会拒绝，不能据此宣称所有 Excel 导出的 XLSX 都兼容。

<a id="硬预算"></a>

## 七、硬预算

| 项目 | 上限 |
| --- | --- |
| 输入 | `min(--max-bytes, 4 MiB)`；读至 EOF，最多读预算加 1 字节以发现增长 |
| 单条目实际解压字节 | 8 MiB |
| 全部条目实际解压字节之和 | 32 MiB，包括未提取的部件 |
| 工作表 | 32 |
| 所有工作表显式单元格总数 | 100000 |
| 每张工作表共享公式组 | 1024 个不同 `si` |
| 每张工作表数组公式 | 128 个范围；不按范围面积分配 |
| 每张工作表合并范围 | 1024；不填充单元格或按范围面积分配 |
| 共享字符串条数 | 100000；不信任声明 count 作为分配提示 |
| 单个文本/公式/属性值 | 65536 个 UTF-8 字节；富文本连接结果也受限 |
| 每工作簿 cellXfs / cellStyleXfs | 各 4096 条 |
| 每工作簿自定义数字格式 | 1024 条；每个代码最多 65536 UTF-8 字节 |
| 保留的数字格式代码、共享字符串加单元格值/公式文本 | 8 MiB；共享字符串被多格引用时重复计量 |
| 每个解析 XML 部件 | 100000 节点、400000 事件、深度 64、每节点 32 属性（含命名空间声明） |
| 每个 XML 树保留的名称、展开命名空间、属性和文本字节 | 8 MiB，重复继承的命名空间按每次使用计量 |
| CLI JSON 报告 | 16 MiB，含最后换行；文本输出也受 16 MiB 限制 |

另外继承[ZIP 元数据预算](container-inspection.md#二固定安全预算)，包括条目数、目录字节和声明压缩比。`capabilities.xlsx_extraction_limits` 列出公开的主要预算，包括 `max_shared_formula_groups_per_sheet` 和 `max_array_formulas_per_sheet`；当前没有调高这些固定预算的 CLI 选项，`--max-bytes` 只能在固定输入上限内收紧准入。

内存中完成解压与解析，预算不是进程 RSS/CPU 硬限额。没有 worker 隔离、超时、取消或 OS 沙箱；不要将其视为可安全处理任意恶意 Office 文件的生产隔离方案。

<a id="失败与验证"></a>

## 八、失败与验证

- `invalid_xlsx` / 退出 2：畸形或歧义结构，包括无效坐标、类型、缓存值、共享锚点/范围或数组冲突、合并范围错误/重叠、样式索引/自定义格式引用错误、CRC/长度不一致。
- `unsupported_xlsx` / 退出 3：明确不支持的 XLSX/XML 特性。
- `security_rejected` / 退出 4：路径、ZIP 元数据策略或提取预算拒绝。
- I/O / 退出 1：打开或读取失败。

以上普通提取失败均为 `status=failed`、`workbook=null`，不返回部分工作簿。CLI 序列化超预算返回顶层错误信封，没有 workbook；完整输出先准备后写 stdout，但写入本身不是原子事务，stdout 失败仍可能截断。核心 API 调用方负责自己的序列化预算。

```sh
cargo test --locked -p fileforge-core xlsx
cargo test --locked -p fileforge-cli --test xlsx
```

合成 ZIP 测试覆盖 stored/deflated、稀疏格、缓存缺失与空字符串、共享字符串、转义、共享锚点解析、稀疏数组范围、公式组预算与冲突、合并范围预算/重叠/稀疏与从属值保留、数字格式声明/索引/引用/预算、关系与 CRC 错误、XML/解压/保留文本预算；CLI 测试覆盖 JSON/文本、退出码、无部分输出和不改写输入。它们不是 Excel/LibreOffice 真实复杂工作簿兼容性认证，也不是所有预算边界的穷举测试；完整检查和平台限制见[测试指南](testing.md)。

<a id="真实生成器烟测记录"></a>

### 1、真实生成器烟测记录

在 Linux 使用 openpyxl 3.1.5 生成含中文、布尔、数字、未缓存公式、日期序列值与样式索引、错误单元格及隐藏空工作表的合成 XLSX，读取结果符合上述子集语义，读取前后输入 SHA-256 不变。此为一次烟测，不代表 Excel/WPS 文件全兼容。OOXML 转义序列按规范解码，例如未转义的 `_x0041_` 会成为 `A`，不保证与生成器内存对象的原始字符串逐字往返。
