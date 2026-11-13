# FileForge Streamlit Demo

用一个 Streamlit 页面体验现有 FileForge，默认在本机浏览器访问。界面保持轻量；读取、解析、文本转换和文档渲染都通过 FileForge 原有 CLI。基础预览不会额外启动 Office 引擎，PNG/JPEG/PDF 导出则调用项目已有的 `render` 路线。

## 启动

在仓库根目录运行：

```sh
./demo/start.sh
```

打开 [本机 Demo](http://127.0.0.1:8765)。停止时在运行终端按 Ctrl+C。

首次启动会在已忽略的 `target/demo-venv` 创建 Python 虚拟环境并安装依赖。每次启动默认用 Cargo 检查源码并增量构建包含图片能力的 CLI，避免误用旧验证二进制；设置 `FILEFORGE_BIN` 时使用指定的可执行文件。需要 Python 3.10+；可用 `FILEFORGE_DEMO_PYTHON` 指定用于创建虚拟环境的解释器。

也可手动运行：

```sh
python3.12 -m venv target/demo-venv
target/demo-venv/bin/python -m pip install -r demo/requirements.txt
target/demo-venv/bin/python -m streamlit run demo/app.py --server.address 127.0.0.1 --server.port 8765 --browser.gatherUsageStats false
```

环境变量：

| 变量 | 用途 |
| --- | --- |
| `FILEFORGE_BIN` | 指定 FileForge 二进制的绝对路径 |
| `FILEFORGE_SAMPLES` | 指定测试目录，默认 `/Users/xjfyt/Desktop/Data/test_data`；页面中也可修改 |
| `FILEFORGE_DEMO_PYTHON` | 首次创建虚拟环境时指定 Python 3.10+ |
| `FILEFORGE_SOFFICE` | 已有 LibreOffice 可执行文件的绝对路径 |
| `FILEFORGE_DECKCRAFT` | 可选 DeckCraft CLI 路径（用于 PPTX） |
| `FILEFORGE_POPPLER_BIN` | 包含 `pdfinfo` 与 `pdftoppm` 的目录 |

界面调用 `engine-preflight` 查询本机渲染依赖，再把选定路径传给 `render`。预检默认仅检查路径，Office → PDF 只需要相应 Office 后端及 `pdfinfo`，页图另需 `pdftoppm`。

更换端口可运行 `./demo/start.sh --server.port 8501`。默认仅监听 `127.0.0.1`，属于本地体验页面，没有公网部署或用户认证。

## 使用

1. 从侧栏选择测试文件，或切换到「上传文件」。临时 / 锁文件自动排除，单文件最多 64 MiB。
2. 「预览」直接显示 PDF、图片、UTF-8 文本、Markdown、CSV/TSV 和 XLSX 已存储值。表格只显示前 200 行；文本最多 1 MiB。DOCX/PPTX 如果含内嵌缩略图就直接显示，完整逐页预览仍跳过。需要页图时到「转换」显式导出。
3. 「读取」调用 FileForge 统一读取，或显式 CSV/TSV 读取。PDF 可选页和部分页模式，正文可下载为 TXT。
4. 「解析」调用显式提取器，展示工作表、稀疏单元格、正文块、幻灯片或 PDF 页。可指定 Excel 工作表和范围，或查看完整 JSON。
5. 「转换」包括文本 → HTML/Markdown，表格 → CSV/TSV/HTML/Markdown，CSV/TSV → XLSX，DOCX/PPTX 正文表示、可选图片转码，以及 FileForge 原有 Office/PDF → PNG/JPEG、Office → PDF。PPTX 默认一次导出全部页面为 PNG，可选页码与最长边；多页打包 ZIP，支持页图总览、逐页预览和下载。文本转换还可另做字节核对。

渲染依赖本机已有的 LibreOffice 或 DeckCraft，以及 Poppler。Demo 自动定位 PATH、macOS 标准应用路径和本次验证使用的本地运行时，不自动安装软件；缺少依赖时仍展示页图目标，明确提示配置原因并禁用执行，不再将其误报成格式不支持。Demo 使用物理临时目录，macOS 字体配置由 FileForge 本体负责，遵循调用方已有设置。XLSX 页图/PDF 默认遵循工作簿打印设置；若指定区域必须同时填写工作表名称，避免误导出整个工作簿。旧 Office 升级 / Pandoc 重排尚未接入此 Demo；扫描 PDF 不做 OCR。

原始样本不被修改：只将选中的输入复制到 `target/demo-data/inputs/`，转换文件写入各自的新输出目录。SHA-256、能力说明、警告、损失、退出码和实际 CLI 参数均可查看。macOS 的 `published_not_durable` 是已发布但未确认目录持久性的状态，界面会提供实际生成文件的下载。

## 文件与检查

- `app.py`：Streamlit 界面与基础预览。
- `style.css`：文档工作台的主题、排版和响应式布局。
- `fileforge_bridge.py`：FileForge 参数组装、调用、产物下载与核对。
- `test_demo.py`：真实 CLI 和 Streamlit AppTest 的端到端回归。

```sh
PYTHONPATH=demo target/demo-venv/bin/python -m unittest discover -s demo -p test_demo.py -v
```

真实 PPTX 渲染测试需要本机测试目录及已有渲染引擎；缺少时明确跳过。测试覆盖整篇 PNG 导出、选页 ZIP、JPEG、无效页码拒绝、产物哈希与源文件不变。当前验证记录见[本体质量复测](../docs/quality-validation-20261110.md)。
