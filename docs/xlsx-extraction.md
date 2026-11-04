# 有界 XLSX 结构化提取

`extract <input> --format xlsx` 读取一个受限的 Transitional XLSX 子集，将已存储的工作表单元格返回到 stdout。它不是转换、计算、渲染或完整 OOXML 验证器。必须显式指定格式；扩展名不参与判断。`inspect` 仍只做 ZIP 元数据与家族候选探测，不会调用此提取器。

## 使用与报告

```sh
cargo run --locked -p fileforge-cli -- --root /path/to/files --json extract book.xlsx --format xlsx
cargo run --locked -p fileforge-cli -- --root /path/to/files --max-bytes 1048576 extract book.xlsx --format xlsx
```

输入通过同一 `Policy` 安全打开普通文件。不会创建、覆盖或删除文件，不访问外部关系目标，不执行宏。JSON 报告沿用基础字段，增加 `workbook`；成功时 `engine=fileforge-xlsx-subset`、`input.detected_format=ooxml_spreadsheet`、`input.evidence=bounded_transitional_xlsx_subset_parse`、`fidelity=structured_data_only`，并附带 `xlsx_subset` 警告，`outputs=[]`。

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

**公式文本与缓存值分开保留。** `formula` 是普通 `<f>` 文本，不加 `=`，不校验公式语法、不执行。`value` 是文件内已有缓存，可能过期；缺少 `<v>` 或空数值 `<v/>` 返回 null，不补成 0。文本缓存 `<v></v>` 可返回空字符串，和缺失缓存不同。示例：

```json
{"row":1,"column":2,"style_index":null,"formula":"1+1","value":{"type":"number","value":"2"}}
```

没有 `--json` 时，先输出工作表数量及缓存警告，再输出转义后的 workbook JSON，避免单元格控制字符直接影响终端。自动化应使用 `--json`。成功不证明缓存新鲜、样式索引有效、业务 schema 满足要求或工作簿能在 Excel 中完整打开。

## 接受范围与拒绝

- 接受 stored / raw DEFLATE ZIP 条目；先应用已有有界 ZIP 元数据检查，再对所有条目限制实际解压量，核对实际长度和 CRC。DEFLATE 必须完整结束且不能有尾随压缩字节。
- 只支持传统 `xl/workbook.xml` 位置、Transitional SpreadsheetML 命名空间和普通 XLSX 工作簿 content type。通过包根关系、工作簿关系和 content-type overrides 定位工作表与共享字符串。不凭扩展名认定 XLSX。
- 检查所有 `.rels` 文件的关系目标必须存在且位于包内；拒绝外部关系，包括外部超链接，不联网。检查关系 ID、工作表名称/ID/目标与单元格坐标的重复或歧义。
- 解析部分仅支持 UTF-8 XML 1.0，拒绝 DTD、处理指令、未知实体与未绑定命名空间；支持正常命名空间前缀。要求显式行号和单元格坐标。
- 拒绝共享、数组、data-table 公式，以及公式共享字符串缓存；拒绝 `cm` / `vm` 单元格/值元数据。普通公式不会展开、计算或验证外部引用文本。
- 不支持 Strict OOXML、XLS/XLSB、宏启用包、图表工作表、非传统工作簿位置。继承 ZIP 子集拒绝规则，包括加密、ZIP64、分卷、data descriptor 和危险/歧义路径。合法但超出子集的文件也可能被拒绝。

**只验证提取所需结构，不完整验证 OOXML。** 已知的视图、样式相关元数据、合并区域、条件格式、数据验证、超链接、表、图形和打印设置等可能被接受但不输出；这些子树和未参与提取的 XML 部件没有完整 schema/语义验证。样式索引只透传，不查 styles.xml，数字日期序列不转日期；命名范围、格式、合并、图片、图表、表结构和打印排版不会重现。未知或不支持的工作簿/工作表顶层元素会拒绝，不能据此宣称所有 Excel 导出的 XLSX 都兼容。

## 硬预算

| 项目 | 上限 |
| --- | --- |
| 输入 | `min(--max-bytes, 4 MiB)`；读至 EOF，最多读预算加 1 字节以发现增长 |
| 单条目实际解压字节 | 8 MiB |
| 全部条目实际解压字节之和 | 32 MiB，包括未提取的部件 |
| 工作表 | 32 |
| 所有工作表显式单元格总数 | 100000 |
| 共享字符串条数 | 100000；不信任声明 count 作为分配提示 |
| 单个文本/公式/属性值 | 65536 个 UTF-8 字节；富文本连接结果也受限 |
| 保留的共享字符串加单元格值/公式文本 | 8 MiB；共享字符串被多格引用时重复计量 |
| 每个解析 XML 部件 | 100000 节点、400000 事件、深度 64、每节点 32 属性（含命名空间声明） |
| 每个 XML 树保留的名称、展开命名空间、属性和文本字节 | 8 MiB，重复继承的命名空间按每次使用计量 |
| CLI JSON 报告 | 16 MiB，含最后换行；文本输出也受 16 MiB 限制 |

另外继承[ZIP 元数据预算](container-inspection.md#固定安全预算)，包括条目数、目录字节和声明压缩比。`capabilities.xlsx_extraction_limits` 列出公开的主要预算；当前没有调高这些固定预算的 CLI 选项，`--max-bytes` 只能在固定输入上限内收紧准入。

内存中完成解压与解析，预算不是进程 RSS/CPU 硬限额。没有 worker 隔离、超时、取消或 OS 沙箱；不要将其视为可安全处理任意恶意 Office 文件的生产隔离方案。

## 失败与验证

- `invalid_xlsx` / 退出 2：畸形或歧义结构，包括无效坐标、类型、缓存值、CRC/长度不一致。
- `unsupported_xlsx` / 退出 3：明确不支持的 XLSX/XML 特性。
- `security_rejected` / 退出 4：路径、ZIP 元数据策略或提取预算拒绝。
- I/O / 退出 1：打开或读取失败。

以上普通提取失败均为 `status=failed`、`workbook=null`，不返回部分工作簿。CLI 序列化超预算返回顶层错误信封，没有 workbook；完整输出先准备后写 stdout，但写入本身不是原子事务，stdout 失败仍可能截断。核心 API 调用方负责自己的序列化预算。

```sh
cargo test --locked -p fileforge-core xlsx
cargo test --locked -p fileforge-cli --test xlsx
```

合成 ZIP 测试覆盖 stored/deflated、稀疏格、缓存缺失与空字符串、共享字符串、转义、关系与 CRC 错误、XML/解压/保留文本预算；CLI 测试覆盖 JSON/文本、退出码、无部分输出和不改写输入。它们不是 Excel/LibreOffice 真实复杂工作簿兼容性认证，也不是所有预算边界的穷举测试；完整检查和平台限制见[测试指南](testing.md)。

### 真实生成器烟测记录

在 Linux 使用 openpyxl 3.1.5 生成含中文、布尔、数字、未缓存公式、日期序列值与样式索引、错误单元格及隐藏空工作表的合成 XLSX，读取结果符合上述子集语义，读取前后输入 SHA-256 不变。此为一次烟测，不代表 Excel/WPS 文件全兼容。OOXML 转义序列按规范解码，例如未转义的 `_x0041_` 会成为 `A`，不保证与生成器内存对象的原始字符串逐字往返。
