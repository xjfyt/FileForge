# ZIP / OOXML 有界检查

`inspect` 在 ZIP 前缀后读取中央目录、相应本地头及需要的 data descriptor，进行一致性、歧义和预算检查。它**不解压、不解析 XML、不校验载荷 CRC、不执行宏**，不是 ZIP 完整性检查器，也不是 Office 格式验证器。核心库的 `detect(bytes)` 仍然只做前缀检测；只有基于文件的 `inspect` 增加此检查。

本文仅描述 `inspect`。显式 `extract --format xlsx|docx|pptx` 会另外执行有界解压、CRC 与所需 XML/关系检查，但仍不是完整 OOXML 验证，见[XLSX 提取契约](xlsx-extraction.md)、[DOCX 提取契约](docx-extraction.md)和[PPTX 提取契约](pptx-extraction.md)。

提取器的**准入策略**与本文的 ZIP 元数据检查是两层：CLI 默认 `--ooxml-compatibility lossy` 只在通过本层安全准入后，对内存中的 XML part 做显式声明的归一化；它不放松本文的中央目录、本地头、预算、CRC、宏/VBA、路径越界等任何检查。输入不以 `PK\x03\x04` 开始时，提取器直接返回 `ooxml_container_mismatch`，而不是把它当作「ZIP 元数据被安全拒绝」。另默认按叶子文件名排除 `~$`/临时系统文件。详见 [OOXML 兼容策略](ooxml-compatibility.md)。

`inspect --sha256` 在上述检查成功后额外读取完整原始容器字节计算 SHA-256；这不是载荷 CRC 或 XML 验证，哈希 I/O 也不计入下列元数据读取预算。详见[哈希边界](architecture.md#三可选完整输入-sha-256)。

<a id="三个家族候选"></a>

## 一、三个家族候选

同时出现精确名称 `[Content_Types].xml`、`_rels/.rels`，并有下列一个主部件条目时，报告对应候选：

| 主部件条目 | `detected_format` |
| --- | --- |
| `word/document.xml` | `ooxml_word` |
| `xl/workbook.xml` | `ooxml_spreadsheet` |
| `ppt/presentation.xml` | `ooxml_presentation` |

名称存在不证明内容有效；即使 XML 内容为空或错误，也可能得到家族候选。不能区分常规文档、启用宏的文档或模板，不能将候选直接映射为精确 DOCX/XLSX/PPTX 类型。未满足完整包标记条件、但通过有限元数据检查的文件返回 `zip`。若出现多个家族主部件则拒绝，不任意选择一个。

成功报告：`engine=fileforge-container-probe`、`input.evidence=zip_directory_and_local_headers`、警告 `payloads_not_validated`，`outputs=[]`。失败不能依据前缀证据推断 ZIP 通过检查。

<a id="固定安全预算"></a>

## 二、固定安全预算

| 项目 | 当前上限 |
| --- | --- |
| 输入文件大小 | 默认 64 MiB，可用 `--max-bytes` 修改 |
| 初始前缀读取 | 8192 字节 |
| ZIP 尾部读取 | 65557 字节（最大注释及结束记录） |
| 中央目录大小 | 1 MiB |
| 条目数 | 4096 |
| 累计读取量 | 4 MiB，包含前缀及重复读取区间 |
| 声明的未压缩字节总量 | 256 MiB |
| 每条目声明压缩比 | 未压缩量不超过压缩量的 1000 倍 |

除输入大小外，其余是实现中的固定限制，没有 CLI 覆盖开关。`input.bytes_probed` 累计已完成读取，重复区间也计数，因此可能大于文件大小。声明压缩量检查不是实际解压限额；XLSX 提取器另外限制实际解压量，其他未来提取器也需要独立执行限制。

<a id="标准-data-descriptor-子集"></a>

## 三、标准 data descriptor 子集

支持通用标志 bit 3 指示的非 ZIP64 data descriptor：无签名 12 字节，或带 `PK\x07\x08` 签名的 16 字节。CRC-32、压缩长度、未压缩长度均为 32 位字段。每条目的本地头和中央目录标志必须一致；本地头中的上述三个字段分别允许为零或与中央目录相等，非零冲突拒绝。

descriptor 必须紧随按中央目录长度定位的载荷，且恰好填满到下一个本地记录或中央目录的空间。长度由这些边界决定，不扫描载荷、不以 CRC 是否恰等于签名值猜测布局；所以无签名 descriptor 的 CRC 为 `0x08074b50` 仍可正确识别。中央目录条目顺序不必等于本地记录顺序。descriptor 读取量计入既有 4 MiB 读取预算。

**这里只比较元数据字段是否一致，不计算实际载荷的 CRC。** 三处 CRC 一致也可能全部是错的；`inspect` 仍报告 `payloads_not_validated`。显式 XLSX 提取在此之后解压所有条目并计算实际 CRC，不能将两个阶段混为完整 OOXML 验证。

拒绝截断、额外间隙、重叠、错误签名、字段不一致和 ZIP64 的 20/24 字节 descriptor。ZIP64 及其扩展/哨兵值仍不支持；这不是对任意流式 ZIP 布局的兼容承诺。

<a id="严格拒绝而非猜测成功"></a>

## 四、严格拒绝，而非猜测成功

仅支持 stored / deflate 方法的受限元数据子集。以下情况返回 `failed`、`security_rejected`、退出码 `4`：

- 元数据畸形、结束记录有歧义、不一致的本地头/中央目录、重叠记录、隐藏条目或无法解释的间隙/前置内容。
- ZIP64、分卷、加密、不满足上述子集的 data descriptor、其他压缩方法、不支持的标志，或可能改变名称解释的 Unicode Path / extended language / Xceed Unicode extra 字段。
- 重复名称、非 UTF-8 名称、绝对路径、含反斜杠/冒号/NUL 或 `.`/`..` 路径组件。
- 超出上述预算，或同时包含多个 OOXML 家族主部件。

这会拒绝某些合法 ZIP/Office 文件；拒绝表示“当前安全检查子集不支持”，不等于文件损坏。普通读取失败仍可返回 `io_error/1`。没有将拒绝偷偷降级为普通 ZIP 成功的 fallback。

`plan` 仍没有转换引擎：检查成功后返回 `unsupported/3`；检查拒绝时保留 `failed/4`，不宣称已找到转换路线。

<a id="可复现-smoke-测试"></a>

## 五、可复现 smoke 测试

先构建 `cargo build --workspace --locked`。下面是 Linux/macOS 的开发检查示例；Python 只用于生成 ZIP 测试数据，不是 FileForge 运行依赖。使用全新临时目录避免覆盖现有文件。

```sh
DEMO=$(mktemp -d)
export DEMO
python3 - <<'PY'
import os
from pathlib import Path
from zipfile import ZipFile, ZIP_STORED
root = Path(os.environ['DEMO'])
with ZipFile(root / 'plain.zip', 'w', compression=ZIP_STORED) as z:
    z.writestr('hello.txt', 'hello FileForge')
for family, part in [('word', 'word/document.xml'),
                     ('spreadsheet', 'xl/workbook.xml'),
                     ('presentation', 'ppt/presentation.xml')]:
    with ZipFile(root / (family + '.bin'), 'w', compression=ZIP_STORED) as z:
        for name in ['[Content_Types].xml', '_rels/.rels', part]:
            z.writestr(name, '<smoke/>')
with ZipFile(root / 'unsafe.zip', 'w', compression=ZIP_STORED) as z:
    z.writestr('../escape.txt', 'must not extract')
PY
./target/debug/fileforge --root "$DEMO" --json inspect plain.zip
./target/debug/fileforge --root "$DEMO" --json batch word.bin spreadsheet.bin presentation.bin --jobs 3
./target/debug/fileforge --root "$DEMO" --json inspect unsafe.zip
./target/debug/fileforge --root "$DEMO" --json plan word.bin --to pdf
```

依次预期：`zip/0`；三个家族候选且批量退出 `0`；安全拒绝 `4`；无转换引擎 `3`。上述文件有真实 ZIP 目录和载荷，但是合成测试素材，`<smoke/>` 不是合法 Office 内容；这也明确演示了候选识别不等于 XML/Office 验证。

对自己有权使用的实际 Office 文件，可执行：

```sh
./target/debug/fileforge --root ./samples --json inspect sample.docx
./target/debug/fileforge --root ./samples --json inspect sample.xlsx
./target/debug/fileforge --root ./samples --json inspect sample.pptx
```

符合受支持元数据子集时应分别得到三个家族候选；否则应检查诊断，不更改扩展名来绕过限制。真实文件 smoke 只证明这些具体输入的有限元数据路径，不代表完整 Office 兼容性。
