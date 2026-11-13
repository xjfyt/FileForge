# FileForge 图解总览

> **对应代码** — `crates/fileforge-cli/src/main.rs`、`crates/fileforge-core/src/`
> **维护提示** — 能力、模块边界、转换或 verify 合同变化时，先更新正文，再复核图示。
> **当前范围** — 图片保留早期概念快照，未覆盖后来实现的 PDF 正文、Office 渲染、图片处理和完整 MCP 子集；当前状态以[能力总览](capabilities.md)为准。
> **图示复核** — 2026-11-04；当前实现基线 `c867a52`，同时核对 CSV/TSV 转换工作区增量；全景/架构已更新，流程图复核后沿用。图示不构成当前工作区或跨平台验收证据。

## 一、阅读边界与事实源

以下三张 PNG 是辅助理解的概念图，不是运行截图、完整调用图或验收证据。图中模块与输出是能力汇总，不表示所有输入均可转为所有输出，也不表示一条命令必经全部模块。当前代码与各功能合同是事实源；规划中、实验性和正式可用能力不得混读。

- 当前能力：[能力总览](capabilities.md)与[格式矩阵](format-matrix.md)。
- 结构与报告：[架构合同](architecture.md)。
- 完成状态：[原始 Milestone 验收清单](milestone-acceptance.md)。
- 图片来源、生成参数与文件摘要：[资产索引](assets/README.md)。

## 二、产品能力全景

![FileForge 能力全景：本地输入、格式探测、文档文本子集、表格转换与字节核对；实验性文件发布及规划能力分区](assets/images/01-fileforge-panorama-v2.png)

当前主线涵盖只读探测、有界 CSV/TSV 与 Office 内容子集提取，以及显式表格转换和确定性字节核对。JSON、文本、HTML、CSV、TSV 是不同命令的报告或产物类型，不能任意互转；子集提取不等于完整文档还原。Agent Skill 已提供，可选 MCP 有十个只读工具；当前已接入 PDF 页数查询、文本层读取及显式 Office/PDF 渲染、可编辑格式转换和可选图片处理。OCR 仍由宿主负责。旧图未涵盖这些后来实现的路线，文件发布另受平台约束。

详见[格式矩阵](format-matrix.md)、[路线图](roadmap.md)及[文件发布边界](atomic-output.md)。

## 三、当前软件架构

![FileForge 概念架构：CLI 调用 Rust 核心，核心处理路径与预算、探测解析、转换核对和报告；提取监督器实验尚未接入主链路](assets/images/02-fileforge-architecture-v2.png)

CLI 负责参数、命令分发与输出呈现，可选只读 MCP 复用核心，当前四工具包含受限 extract，但不开放转换/verify/文件发布；图中三工具标注是历史示意，当前范围以[MCP 契约](mcp-stdio.md)为准，Skill 仅提供用法指导；核心承载文件处理和报告合同；图中四个核心区域表示职责而非独立 crate 或固定执行顺序。输出通常是 stdout，文件发布需要显式启用且仍是实验性能力。提取进程监督器只是独立实验，不代表主 CLI 的解析器已经获得进程隔离。

详见[架构与报告契约](architecture.md)和[提取隔离提案](decisions/ADR-0002-extraction-containment.md)。

## 四、表格转换与字节核对

![转换与核对概念流程：明确输入选项、安全打开、有界解析、生成内容后输出；verify 用相同选项重新生成并逐字节比较候选文件](assets/images/03-convert-verify-flow.png)

`convert` 在支持的路线中生成完整内容，默认写 stdout，也可选择实验性文件发布。`verify` 是独立的只读命令，使用相同选项重新生成受支持路线的产物并比较候选文件；它不会发布文件。图中“一致／不一致”仅表示成功完成比较后的结果，打开、解析或预算失败另行报错，不能归为普通不一致。

“生成完整内容”只指已支持转换路线的产物完整，不表示源文档全部信息无损保留。字节一致不等于视觉或语义等价，也不证明来源真实性。Office 渲染已通过独立 `render` 接入，其外观验收不能由 `verify` 替代。

详见[确定性转换产物核对](architecture.md#十五确定性转换产物核对)、[CSV/TSV → HTML](html-conversion.md)和[XLSX 表格转换](xlsx-table-conversion.md)。
