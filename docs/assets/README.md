# FileForge 图片资产索引

> **维护提示** — 能力或合同变化时复核图示；替换图片时同步更新摘要、尺寸、提示词和来源。
> **最后复核** — 2026-11-04，已实际查看三张当前图的文字、箭头和能力分区；不代表新增运行能力或平台验收通过。

## 一、来源与使用边界

当前全景图和架构图由内置 `image_gen.imagegen` 重新生成；流程图沿用已生成且复核仍准确的版本。三图均为 1672 × 941 PNG。工具未返回具体模型标识，`model_id` 保留 null，不声称已核验某个 GPT-image 具体型号或版本。

全景与架构参考 `c867a52` 及本次 CSV/TSV 转换工作区；流程图仍适用已有转换/字节核对合同。它们是概念说明，不是运行截图、完整调用图、通过测试或跨平台支持证据。当前代码和功能合同优先。

README 直接嵌入当前图片，使用仓库相对路径，不依赖公开图床。可访问私有仓库的读者可查看；没有仓库权限的读者不会因此获得访问权。图示说明见[图解总览](../01-visual-atlas.md)；精确提示词、来源、尺寸和文件摘要见[机器可读记录](provenance.json)。摘要仅识别字节，不证明内容正确。

## 二、当前文件与摘要

| 图片 | 用途 | SHA-256 |
| --- | --- | --- |
| [产品能力全景 v2](images/01-fileforge-panorama-v2.png) | 已目视复核，README 直接展示 | `20d1fb83f6d2adaae4e96deaf79767173bf52b346fda4b263e8583ecc97055b4` |
| [软件架构 v2](images/02-fileforge-architecture-v2.png) | 已目视复核，README 直接展示 | `ecc6a6bdb00566dade9756587d8aa1c2156fc1a529de38c8c6dd6a268f589533` |
| [转换与核对流程](images/03-convert-verify-flow.png) | 已目视复核，README 直接展示 | `afef14e39e73c8f9dee1ca5163c5bc10b035702d2331cf40b2178e831afa85e3` |

## 三、当前图片生成提示词

### 1、产品能力全景

Use case: infographic-diagram. 为 FileForge 私有 Rust 文件工具项目的 GitHub README 生成一张专业产品能力全景图。白底，深蓝标题，蓝青绿色分区，少量橙色虚线规划区域，横向16:9，中文字清晰、留白充足，无开源或许可证标识。标题“FileForge 产品能力全景图”。左边“本地文件”箭头指向中央FileForge；中央并列四块“格式探测”“文档文本子集”“表格转换”“精确字节核对”；右边产物集合写“JSON · 文本 · Markdown”“HTML · CSV · TSV”，集合表示不同命令的输出，不画任意互转。下方分开三条明确区域：绿色“已提供：Agent Skill”；蓝色“实验性：只读 MCP · 受限文件输出”；橙色虚线“尚未实现：PDF 正文提取 · Office 渲染 · OCR”。底注“子集提取不等于完整还原”。只读 MCP 不是通用提取或转换服务，不把MCP/Skill画为规划中。不添加其他能力，不画GUI或云服务。

### 2、软件架构

Use case: infographic-diagram. 为 FileForge 私有 Rust 项目 GitHub README 生成专业软件架构图。白底、深蓝青绿色、横向16:9、清楚准确的中文。标题“FileForge 软件架构”。顶部两个独立入口并排：“CLI 命令行”“可选只读 MCP”，各有向下箭头进入中央大框“Rust 核心”；在MCP入口框内小字“仅能力查询 / 探测 / 规划”。中央核心并列四格“路径与预算”“探测与子集解析”“表格转换与字节核对”“报告”，并列职责不要画串行流水线。左侧“本地输入文件”箭头向右进入核心。右侧从核心出来箭头到“CLI 标准输出 / 受限文件输出”，不要从 MCP 直接连接文件输出。MCP框旁注明“默认关闭 · 显式输入根”。在 CLI 上方或旁边独立小标签“Agent Skill：用法指导”，用虚线指向CLI，不能作为运行时核心。底部独立虚线框“隔离提取监督器：实验，未接入主链路”，绝不连到核心主流程。底注“MCP 不开放提取、转换或文件发布”。无GUI、云服务、开源或许可证图标。箭头方向准确，不新增未实现能力。

### 3、转换与核对流程

绘制 FileForge 表格转换与校验流程图，白底深蓝青色，横向16:9，中文准确。上方主线从左到右：输入与明确选项 → 安全打开 → 有界解析 → 生成完整内容 → 输出到 stdout 或 实验性文件发布。下方独立泳道：相同选项重新生成 → 与候选文件逐字节比较 → 一致 / 不一致。底部小字“校验字节一致，不代表视觉或语义等价”。虚线标注“Office 渲染：规划中”。不展示不存在的功能。

## 四、历史版本

以下旧版图片保留，不再用作 README 主图。旧全景把 MCP/Skill 标为规划中，已不符合当前能力；旧架构未包括可选只读 MCP。原始提示词、基线与摘要保存在 provenance.json 的 historical_assets，不能作为当前状态依据。

- [images/01-fileforge-panorama.png](images/01-fileforge-panorama.png)，SHA-256 `c5f299d1a1f923eaaebf1586d994a4e9e4f564eaf94ce903a974c4e3b2a4a0a3`。
- [images/02-fileforge-architecture.png](images/02-fileforge-architecture.png)，SHA-256 `24df158f0e9f08ea8b86699e510f6b2a2c5670c58653e1f02f5a01eb3e1ca290`。

当前能力说明：上述图片及原始提示词保留生成时的三工具 MCP 示意。新增受限 fileforge_extract 后，当前为四个只读工具；图片不作为现行接口合同，详见[MCP 契约](../mcp-stdio.md)。convert、verify 与文件发布仍不通过 MCP 暴露。
