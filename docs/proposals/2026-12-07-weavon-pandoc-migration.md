# FileForge 内置转换与 MiWork Pandoc 兼容实施计划

日期 2026-12-07。基线为 FileForge `7d2ca2f`、Weavon `a75dcb810c87777066983946a435a89c170ea650` 和 MiWork 受管 Pandoc `3.10`。保持现有 FileForge 与 Pandoc 分发。本计划包含代码、消费者接入和测试，正式发版、停止分发及卸载另行安排。

## 一、目标和验收边界

让 MiWork 支持的本地转换及 Word Markdown 创作能够在仅有 FileForge 的环境里运行，同时允许新旧核心、FileForge 与技能独立升级。现有 `convert`、`document`、`render`、`reformat --backend pandoc` 和协议 v1 继续支持既有调用者。

| 能力 | 现有业务语义 | 本轮实施与验收 |
| --- | --- | --- |
| MD/HTML → DOCX | 转换正文；常用段落、目录层级、列表、表格、公式、链接和图片 | 首批原生路线；核对 OOXML 结构、资源、中文和代表样本版式 |
| DOCX → MD/HTML/TXT，HTML → MD/TXT，MD/TXT → HTML，TXT → DOCX | 现有 MiWork 自动推断格式，FileForge 外部后端的 TXT 使用字面输入和纯文字输出 | 原生后端显式区分 `fileforge` 和 `miwork-pandoc` 语义；保留兼容的 HTML 片段和 TXT 表示；覆盖 `.md`/`.markdown`、`.html`/`.htm` 别名 |
| RTF/DOC → MD/HTML/TXT | MiWork 把 DOC、RTF、DOCX 归为 Word 家族；旧二进制 DOC 的生产路线和 RTF 需分别实测 | RTF 可直接使用 Weavon；DOC 通过已有 Office/LibreOffice/WordCraft 升级能力衔接，验收缺口单列，无可靠路径时沿现有错误/回退规则 |
| Markdown → Pandoc JSON | 技能解析 AST 后套用项目 Word 样式 | 提供具备固定 API 版本的 JSON 产物；公共、繁中、国际技能对照同一 Word 规格，旧宿主可回退 Pandoc |
| MD/TXT → PDF 和 PNG/JPG | PDF 通过 DOCX 交 Office，页图通过 HTML 片段交浏览器及 Hayro | 本轮替换中间转换，保留布局和选页合同；独立 PDF 排版另行取证 |
| PDF → DOCX | MiWork 走现有云路线；FileForge 可仅转存文字层 | 保持 MiWork 路由；保留 FileForge 原有桥接，评估原生复制该子集；回执始终明确文字层与版面损失 |
| 其他 Pandoc 格式、过滤器与模板 | 本地仓可见调用只有上述子集 | 记录可扩展能力；Lua、WASM、任意插件、外部程序、任意模板及全格式 CLI 兼容均按独立需求接入 |

## 二、FileForge 实施

1. 选取上游库的 Markdown、HTML、Office 功能，以固定 Git 提交和 Cargo 锁编译进 FileForge。复用常规发行包名和现有运行时条目，FileForge 工具链固定 Rust 1.99.0。MiWork 核心工具链保持原版本。机器能力通过 `capabilities.reformat.default_backend`、`native_document` 及 `optional_routes` 中的 `backend: native` 声明。
2. `reformat --from … --to … --profile fileforge|miwork-pandoc --output-dir … --json` 默认调用 FileForge 的内置转换。默认 `fileforge` 保持显式 TXT 字面语义并输出可独立打开的 HTML；`miwork-pandoc` 使用历史 Markdown 解释和 HTML 片段，并保持 `.txt` 的旧输出表示。MD → JSON 走同一暂存、回执和输出校验。原有外部后端仍可通过 `--backend` 选择。产物在私有目录中生成并带清单、大小、源/产物 SHA-256。
3. 新后端在 worker 内用受限 `Host`，只读 FileForge `Policy` 下从主文件目录解析的相对资源，禁止默认联网或执行程序。拒绝穿越、绝对路径和符号链接等未经准入的资源，限制每件、总字节和数量。对 UTF-8 换行先归一化，摘要仍绑定原字节。记录真实损失和不可保留资源；通过输出预算、文件格式及原子发布检查。旧原生/外部引擎的信任参数继续各按原约定。
4. 使用真实 CLI 测试功能开关、JSON AST、表示差异、相对资源、无网络、坏输入、超限、错误摘要及未发布输出。同步能力表、格式、集成合同、技能说明和相应清单。用原创合成回归覆盖私人语料缺少的项目。

## 三、消费者接入与切换

1. MiWork 复用 FileForge 运行时发现、进程超时/取消及私有作业目录。切换范围限定到原 Pandoc 转换位置，包括 PDF 和页图的中间转换；保留已有 Office、浏览器、Hayro 和市场路由。验证 CLI schema、源摘要、预期输出格式、产物大小、路径与 SHA-256，复用现有发布和账本。旧 worker 及不支持的路线按既有 Pandoc 路径处理；取消、源版本变化、文件授权失败和发布失败不触发回退。新路径首轮显式启用，稳定后另行切换默认策略。
2. 向技能提供受管的 `MIWORK_FILEFORGE_EXE`，三份 `office-docx` 包只在受管兼容 worker 上用原生 AST；能力缺失或旧宿主走原 Pandoc 发现，现有 JSON 创作无需解析器。测试两种 worker、旧 worker、无 Pandoc、非英文路径和技能原始 Word 样式。更新对应文档和市场矩阵。本轮保留 Pandoc 的运行时目录、下载与管理入口。
3. 隔离的 MiWork stdio 核心验证新旧组合、无 Pandoc 及回退。输出由真实工具验收，核对子进程回执、文件及账本。相关工作按 FileForge、MiWork 和 MiMouseExtensions 的 owner 分开复查，各仓保留正在编辑的无关文件。

## 四、真实语料与回归

使用操作方指定的私有 `test_data`，当前发现 175 个文件。主测试集为 34 份 MD、65 份 TXT、24 份 DOCX 和 1 份 HTML。DOC、XLS、XLSX、PPT、PPTX、PDF 纳入原有能力回归，按其路由选用已有后端。RTF 的代码页、格式损失和拒绝路径由合成回归覆盖。对没有对应输出语义的格式记为不适用。测试在私有暂存目录运行，读取原件且首尾比对摘要。不出网、不将正文、原始路径和转换产物提交到仓库。报告用相对样本的匿名标识、格式、类别、原因及汇总计数。

| 层级 | 验证方法 | 通过条件 |
| --- | --- | --- |
| 源与工件 | 输入/输出摘要、UTF-8、HTML、OOXML 容器、产物大小及拒绝时无产物 | 所有成功输出通过对应技术校验；原件全量摘要一致 |
| Pandoc 对照 | 固定项目 Pandoc 3.10，分别复现 MiWork 和 FileForge 的现有参数；比较 AST/文本、标题、表格、列表、图片、公式、脚注、链接及差异 | 逐路线记录候选成功、基线成功和语义异同；回归、可解释差异、基线自身失败分别统计 |
| 功能及负例 | 用合成样本测试 CRLF/LF、UTF-8 BOM、非 ASCII 路径、受限图片、旧包拒绝、缺少外部引擎、错误摘要、超限和取消 | 行为可复现、错误可归因；无不明丢图和静默回退 |
| 产品与表现 | 技能真实生成，MiWork 真实工具执行，代表性 DOCX/PDF 页图检查，Windows/两类 macOS/两类 Linux 及 Windows ARM64 最终包验证 | 区分本机结构通过、视觉观察和其他平台证据；未运行项保持待验 |

执行顺序为计划定稿、FileForge 和测试工具并行实现、消费者契约联调、真实语料全量回归、差异修复与报告。报告另列暂未纳入的 Pandoc 通用接口和缺乏真实环境的验证。停发 Pandoc 的前提是各消费者在无 Pandoc 条件下通过其适用的真实任务并完成六平台发行包验收。

复测入口见 [私有语料对照工具](../../tests/corpus/README.md#private-corpus-comparison-with-pandoc)。主矩阵为 307 个基本转换，加 9 个 FileForge PDF 文字层转 DOCX；对于后者，基线用原有的 Pandoc 文字层桥接。读取及 PDF/PPTX 首页回归另行比较旧 FileForge。用独立文件夹冻结每份候选，避免同时构建的 feature 组合覆盖待验证的二进制。

## 五、Windows x64 执行记录

| 项目 | 结果 |
| --- | --- |
| FileForge 最终开发候选 | SHA-256 `62fce568684b18e0998ee485cdddef1ab47c758a25ca47e5d883123519195d7c`。原生后端 16 条路线，全 feature 能力合同通过。默认 workspace、原生 Office/PDF、六平台工作流配置、许可清单与文档检查分别执行。 |
| 私有语料 | 175 份源文件摘要全部保持一致。316 个转换案例中 312 个产物通过技术核验，305 个与 Pandoc 对照的规范化正文一致。两份远程图片 Markdown 由原生后端明确拒绝，两份 PDF 与旧文字层桥接一起拒绝。 |
| 差异归因 | 两份 TXT 在沿用 Markdown 语义时出现公式和强调细节差异。同一 DOCX 在三条输出路线上多解析出引用块，正文顺序有差异。CP936 RTF 的旧解析器和新解析器均出现乱码，原生回执已标记代码页损失。 |
| 既有能力回归 | 175 份的存储正文读取状态与旧 FileForge 一致，9 份 PDF 和 15 份 PPTX 首页均成功且通过产物核对。6 份二进制 DOC 在原 Pandoc 的直接 MD 转换中均拒绝，存储正文仍可由 FileForge 读取。 |
| Word 技能 | 三市场均完成无 Pandoc 真实生成和旧 worker 回退。每个市场的 34 份 Markdown 中，15 份 Word 规格完全一致，2 份只差列表尾部空白和 run 划分，17 份沿用相同的现有技能拒绝条件。 |
| MiWork 真实核心 | 最终 Windows x64 `product-stdio-embed` 开发核心在无 Pandoc 的隔离环境通过 6 个用例。验证 Word 内嵌图、HTML、带图 PNG、Word 打印 PDF 的中文回读、远程资源拒绝与取消不发布。旧 FileForge + Pandoc 回退另通过 1 个带图页图用例。 |

语料报告仅保留匿名案例、原件完整性、结果与诊断。源码改动保留兼容开关、旧 worker 处理与现有 Pandoc 供给。Windows x64 开发候选的结果须与其他平台最终发行包证据分别记录。

## 六、默认转换与供给调整的早期验收记录

2026-12-07 后续实施取消中文包 Pandoc 的默认下载和打包供给，保留按需安装及对已安装副本的兼容。中文核心默认在旧 Pandoc 路位尝试具备相应能力的 FileForge，旧 worker 可复用已安装的 Pandoc。`MIWORK_FILEFORGE_PANDOC_COMPAT=off` 保留回退入口；国际及繁中包可显式启用新路线。

卷根模式通过已打开的源目录句柄补齐 `missing_resources` 声明的本地相对资源，授权后复制到私有快照并限一次重试。远程图片保持明确拒绝。兼容性对照继续以项目实际部署的 Pandoc 3.10 为准，先处理 HTML 数学表示与 RTF 代码页，再按真实语料登记仍存在的差异。

此处记录常规发行整合前的 Windows 候选和六目标依赖验证结果。历史版本的审查例外只覆盖对应旧源码、锁文件和工具链。

| 项目 | 后续执行结果 |
| --- | --- |
| Windows x64 优化候选 | FileForge SHA-256 `5761f157d06e3de5f897b4f7080728a6b731fc6c3c9daae505cc9a6abc229bbe`。原生 AST 能力已启用，严格 PE 审计通过，未见未知、延迟或动态 MSVC CRT 导入。 |
| 优化候选语料复测 | 175 份原件摘要一致。316 个转换中，312 个产物通过技术校验，305 个规范化正文一致，255 个规范化 AST 完全一致。剩余 7 个有效产物存在正文差异；两份远程图片 Markdown 按资源策略拒绝，两份 PDF 在新旧文字层转换中均拒绝。 |
| 中文运行时供给 | 冻结的 Windows x64 核心 SHA-256 `06d10b790774942cb38a7b5dca514f02725a6d2caff3fe105ea1e0d24b92b8dc`。回环服务验证冷启动和全量修复均无 Pandoc 请求，单项安装下载并校验归档成功。未带版本标记的旧 FileForge 由已校验的最新版本测试归档实际替换。 |
| 默认转换和旧版兼容 | 冻结核心搭配优化候选、不设兼容开关且无 Pandoc，通过带图 DOCX、HTML、带图 PNG、Word 打印 PDF、远程资源拒绝、取消不发布六项验证。同一核心搭配旧 FileForge 和 Pandoc，通过带图页图回退验证。 |
| 语义与降级 | 常见中日韩旧 RTF 可恢复正文，回执报告布局和样式损失。兼容模式的普通 HTML 公式与 Pandoc 3.10 表示对齐。复杂数学和强调转换仍有已登记差异；旧式 VML DOCX 文本框的阅读顺序差异已新增诊断，产物字节与修订前一致。 |
| 发行验证 | 六目标的依赖元数据可解析。Windows x64 通知清单核对 285 个依赖；分发审查仍拦截源码嵌入数据、原生运行时和新增 Weavon 链接变体。其他五目标的最终包及 Unix 受限工作区测试尚无实跑证据。 |

## 七、整合到 FileForge 的常规发行

原型阶段的专用构建和后端名称已撤销。默认 CLI 及常规发行包使用同一个 FileForge 可执行文件。`fileforge reformat` 默认执行内置文档转换，回执标记为 `native`。MiWork 和三市场 Word 技能直接使用此入口，继续按能力探测兼容旧版 FileForge。上游来源仅在依赖和许可资料中登记。

Windows x64 常规优化候选 SHA-256 `047b20e9e339a7e93105c20293bd5547b2ac83e4e54e78e034104161fa53a750`。默认命令在 175 份原件上复测 316 个转换，结果维持 312 个技术有效、305 个规范化正文一致和 255 个规范化 AST 一致。三市场 Word 技能用同一候选生成 Word，规范化 OOXML 与旧 FileForge 加 Pandoc 组合一致。

Windows x64 默认 workspace 测试与完整功能构建的转换、能力合同测试均通过。默认构建在空 PATH 下可将 Markdown 转成 DOCX。完整功能候选通过严格 PE 检查，沿用 `fileforge-0.0.1-win32-x64-unsigned.zip` 的本地归档合同。六个目标的依赖图离线解析通过。实际 Windows 许可审计核对了 285 个包和两份 Rust 补充声明，仍有三项审核阻断。

重编后的 Windows x64 MiWork 核心 SHA-256 `98ad2d8ce0f07915f9651f5a1a28bfec93376f294b9ceac51b570a3d157b0ad2`。同一常规 FileForge 候选在无 Pandoc 环境通过 6 项端到端转换和失败处理测试。MiWork 回执记录 `fileforge-native`，带图 PNG 和 Word 打印 PDF 同时标记后续排版引擎。换用已发行的旧 FileForge 及已安装的 Pandoc 后，带相对图片的 PNG 转换回退用例也通过。

提交前重跑语料后，技术验证失败数为 0，严格 AST 一致判定为 false。两份 TXT 的四条输出有数学解析或写出差异，一份 DOCX 的三条输出有旧式文本框顺序差异。多文件审核端到端套件用 FileForge 和显式回退的 Pandoc 分别运行，各通过 3 项，验证 DOCX、事实保留和重启后的产物回读。

发布顺序为先完成常规 FileForge 包的分发审查和六目标验收，再更新各平台 FileForge 供给，最后放行取消 Pandoc 默认供给的中文核心和技能组合。已有 Pandoc 副本和按需安装可以为旧 worker 提供兼容回退。通用 Pandoc CLI、Lua 过滤器和任意模板超出本计划的 MiWork 替代范围。
