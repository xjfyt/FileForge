# PDF 性能与效果对照（Windows，2026-11-12）

对照基线为 FileForge `44816db`，前后都用 `cargo build --locked --release -p fileforge-cli` 构建。
样本来自用户提供的目录：12 份 PDF 共 75 页，另有 54 份 DOC、DOCX、Markdown、PPT、PPTX、XLS 和 XLSX。
外部对照使用本机 WorkBuddy 5.9.3 的 `workbuddy-pdf 0.1.0`、Poppler 和 PyMuPDF 2.1；没有把这些组件加入 FileForge 的运行依赖。

## 27 页报价合同

预热一次后，每条命令交替独立启动三次，取墙钟中位数，包含启动、解析和序列化/落盘，不含大模型、预览 UI 或安装时间。

| 路径 | 中位数 | 产出 |
| --- | ---: | --- |
| FileForge 基线正文 JSON | 25.41 ms | 文本及原始页号 |
| FileForge 新版正文 JSON | 16.70 ms | 与基线一致（忽略作业 ID 和耗时） |
| FileForge 新版 Markdown | 15.90 ms | 带原始页号的文字层 |
| WorkBuddy Markdown | 99.48 ms | 文字层、版式启发式标记 |
| Poppler `pdftotext -layout` | 65.67 ms | 纯文本，用空白对齐，未返回单元格 |
| FileForge 新版框线表格 JSON | 19.71 ms | 21 张表，带锚点及跨格几何 |
| WorkBuddy 表格 JSON | 1498.83 ms | 22 张表 |
| PyMuPDF `find_tables(strategy="lines", use_layout=False)` 加 `extract()` | 858.00 ms | 21 张表；包含 Python 启动 |

逐页只保留字母和数字后，FileForge 与 WorkBuddy 的主样本正文序列 27/27 页相同；这不验证标点、空白或视觉版式。
按页号及网格尺寸唯一配对的 21 张表中，对齐的 868 个单元格跨度均一致，去除空白后 821 个正文完全一致，其余 47 个仅非字母数字字符不同；
148 个包含小数的单元格，其小数序列均一致。WorkBuddy 的第 1 页无闭合框线表不在 FileForge 子集内。
抽查渲染后的第 15 页，确认模型条件与数值分属同一行的不同列，表格边框和页码与提取结果对应。
WorkBuddy 是对照输出，不是独立的标注真值。

## 全部样本

- 12 份 PDF 的旧入口默认报告与基线一致（忽略作业 ID 和耗时）。单独的 7 次前后交替复测中，27 页和 14 页文件的端到端正文耗时分别从约 26.9 → 17.1 ms、21.2 → 14.2 ms。10 份带文字层 PDF 的文件中位数约 9.5 → 9.7 ms，小文件主要受进程启动影响，未观察到稳定提速。
- 10 份带文字层的 PDF，FileForge 返回 26 张框线表，WorkBuddy 返回 40 张表。闭合网格命中在 3 份文件，其余样本包含开放或无边框的表；不把表数当作召回率，也不把缺少结果当作没有表格。对照工具的文字层及版式也可能有缺失。
- 两份纯扫描件共 16 页。FileForge 报告全部待 OCR，没有生成空白正文当作已读。WorkBuddy 的本机 CLI 对一份报 OCR 组件不可用，另一份以 Windows 进程异常结束；Poppler 和 PyMuPDF 的文字层也为空。另用 Poppler 150 DPI 渲染及 [Windows 内置 OCR](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr.ocrengine)（简体中文语言包）做了独立实验：16/16 页有文字，解码加识别中位数约 200 ms/页，整批 PNG 渲染约 5.4 s。一个抽查页的标题、节名与代码头文件名均命中；没有全文准确率标注，OCR 未接入 FileForge。
- 非 PDF 统一读取：54/54 与基线一致，其中 52 成功，2 仍按原契约不支持。66 个输入的前后 SHA-256 一致，未写回输入。
- [PyMuPDF 的表格接口](https://pymupdf.readthedocs.io/en/latest/page.html#Page.find_tables) 可尝试按文字位置恢复无边框表。主样本启用默认版面分析时，表格提取约 20 秒；关闭版面分析的文字策略发现了 20 个候选网格，未验证单元格正确性。保留正文与框线分开的设计，避免让所有读取为复杂版面付出成本。

## 复测

保存修改前的 release 二进制到单独路径。只读取样本；以下命令将匿名指标输出到 stdout。外部工具参数可省略。

```powershell
python scripts/benchmark_pdf.py --data $dataRoot --baseline $baselineExe --fileforge $newExe --workbuddy $workBuddyPdfExe --pdftotext $pdfToTextExe --repeats 3
```

真实样本和原始提取内容不纳入 Git。命令用法、页码与预算见 [PDF 提取契约](stored-text-extraction.md#pdf-markdown-与框线表格)。
