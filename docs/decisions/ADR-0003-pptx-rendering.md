# ADR-0003：PPTX 渲染候选与显式外部后端

- 日期：2026-11-04
- 状态：**提案，未集成、未完成验收**；DeckCraft 仓库软件的构建/执行仍待用户具体批准
- 依据：[上游审计](../upstreams.md)、[已执行 POC](../poc-results.md)、[ADR-0001](ADR-0001-dependency-selection.md)

<a id="结果优先的选择"></a>

## 一、结果优先的选择

不选择 libreoffice-pure 0.5.8 为默认 PPTX 渲染器：已有小型 POC 出现继承布局重叠、4:3 变 16:9、PDF 丢正文段与 PNG 中文方框。同一输入的真正 LibreOffice 参考输出正常。这只证明该合成样本上的差异，不是 LibreOffice 完全兼容或生产安全认证。

**DeckCraft 是下一轮纯 Rust 实测候选；真正 LibreOffice 是显式可选的外部后端候选。** 若纯 Rust、单二进制、无外部办公软件均为硬约束，当前没有已验收的通用 PPTX 保真实现。AnyDoc/office_oxide 的提取结果与 officekit 的 OOXML 模型能力不能替代渲染证据。

<a id="deckcraft-的已知边界"></a>

## 二、DeckCraft 的已知边界

只读源码检查显示独立的 PPTX/model/fonts/text/render/pdf crate，CPU 渲染与 OpenType shaping；DeckCraft 上游工作区声明 MIT OR Apache-2.0、Rust 1.95，并有固定 git craft-libs、Krilla patch 与 egui fork。应先固定提交，执行独立 headless POC，再决定最小库集成范围，不整体引入 GUI/更新/MCP 功能。上游平台声明不能代替本项目平台实测。[清单](https://raw.githubusercontent.com/storytold/deckcraft/main/Cargo.toml)、[CLI](https://raw.githubusercontent.com/storytold/deckcraft/main/apps/deckcraft-cli/src/help.rs)

- 当前 PDF 导出是每页栅格图叠加不可见可搜索文本层，默认 200 DPI；不能宣传全矢量 PDF。需验证放大、打印、体积及文本层位置。[实现](https://raw.githubusercontent.com/storytold/deckcraft/main/crates/pdf/src/lib.rs)
- 未设置 `CRAFT_FONTS_DIR` 时 craft-fonts 构建输入为空；内嵌构建排除 Source Han Sans/Serif、Noto Sans CJK SC 等指定家族。另有系统/用户字体与 cluster fallback，因此不能据此断言不支持中文；必须固定并验证实际中文字库、替代与嵌入策略。[字体模块](https://raw.githubusercontent.com/storytold/deckcraft/main/crates/fonts/src/lib.rs)、[构建逻辑](https://raw.githubusercontent.com/storytold/deckcraft/main/crates/fonts/build.rs)

以上是可变 main 的源码观察，不是锁定发布包的执行结果。尚未执行 DeckCraft，也未证明其输出优于其他候选。

<a id="拟议架构与安全门槛"></a>

## 三、拟议架构与安全门槛

1. 使用窄 `RenderBackend` 边界，按引擎/版本/输入/输出分别登记能力；报告页面数、字体策略、警告和已知损失。
2. DeckCraft 保持实验性可选后端。外部 LibreOffice 仅在用户明确选择或配置允许时启用，不静默 fallback、不自动安装。缺失时返回明确错误。
3. 外部路线先考虑 PPTX → PDF，再由另一个已验收 PDF 栅格器生成 PNG；分别验证两段，不能以 PDF 栅格成功代替 PPTX 保真验收。
4. 外部执行须先具备隔离工作目录、独立可写 user profile、禁网、宏/外链禁用策略、超时/内存/输出限制、进程树终止及安全失败清理。直接传参数数组，不经 shell；输出检验成功后再原子提交，禁止覆盖源文件。各平台隔离机制须独立证明，不能沿用 Linux 测试结论。
5. `--headless` 只代表无界面，**不是沙箱**。未满足上述 containment 前，不开放不可信输入生产执行。官方提供 `--convert-to`、`--outdir` 和 `-env:UserInstallation`；Windows 命令行可用 `soffice.com`。[参数说明](https://help.libreoffice.org/latest/en-US/text/shared/guide/start_parameters.html)、[转换过滤器](https://help.libreoffice.org/latest/en-US/text/shared/guide/convertfilters.html)

LibreOffice 官方支持 Windows/macOS/Linux，但安装体积、独立更新与字体一致性仍是部署成本。其 MPL-2.0 及第三方组件许可不能误写成 MIT；若捆绑，需逐版本核对分发、源码提供、NOTICE 与字体义务。DeckCraft 的顶层宽松许可同样不代表全传递依赖与字体审计完成。[平台要求](https://www.libreoffice.org/system-requirements/)、[许可](https://www.libreoffice.org/licenses/)

<a id="验收与重新决策"></a>

## 四、验收与重新决策

- 固定版本/提交、锁文件、字体集与参考产物；取得执行批准后再运行 DeckCraft。保留真实 LibreOffice 对照，有条件时使用 PowerPoint 导出参考。
- 覆盖 4:3/16:9/自定义尺寸、多页、母版/主题/占位符继承、简繁中文与中英混排、字体缺失、段落换行、表格/图表、图片裁剪、透明度、旋转组合及 EMF/SVG。SmartArt、OLE、公式等逐项定义支持或明确警告。
- PNG 与 PDF 分别检查外观；PDF 另查页数、尺寸、文本完整性。中文缺字、丢文字、重叠和错误页面尺寸为关键失败，不能被退出码 0 或可解析文件抵消。
- 完成脱敏真实语料回归、三平台 clean build/运行、断网及恶意/损坏输入测试、完整依赖许可/SBOM 检查后，才决定默认后端与保真等级。

本提案不改变现有 CLI capabilities，不引入运行依赖，不宣称完成跨平台、安全或生产保真验收。
