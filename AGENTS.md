# FileForge 维护与能力判断

- 开始功能讨论或接入前，阅读 [当前能力总览](docs/capabilities.md)；按格式查 [格式矩阵](docs/format-matrix.md)，对 MiWork 接入查 [覆盖对照](docs/miwork-coverage.md)。历史实验、ADR、里程碑和 Demo 按钮不是当前完整能力表。
- 在断言“不支持”前，核对当前二进制 `capabilities`、相关子命令 `--help` 及实现。区分编译 feature、已配置的外部依赖、输入子集准入和实际输出质量；某个环境未安装引擎不等于项目没有该能力。
- PPTX/PPT → PNG/JPG、Office → PDF 使用 `render`，默认一次导出全部页面；可编辑文档转换使用 `reformat`。`convert` 是原生存储内容转换，`image` 是已有位图处理，`extract-image` 是原始内嵌图片导出。不能把其中一个命令的目标枚举或选择规则推广到其他命令。
- 改变能力时，同步实现、机器能力报告、总览路线表、对应格式/集成文档和技能说明。运行 `cargo test --locked -p fileforge-cli --test capability_docs` 及全功能变体，再运行 `python3 scripts/check_docs.py`；具体命令见 [测试指南](docs/testing.md)。
- 保留真实 `warnings` / `losses` / `diagnostics`；常规说明在 `notices`。读取成功、产物哈希一致和视觉保真分别陈述，不能互相替代。
