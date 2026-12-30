# 研发档案

本目录保留各阶段当时的判断和测量数据。报告、表格及日志中的目标和同名旧档位统一使用当前拼写，历史档位仍按当时的规则解释。基准快照的策略名称和归档链接已同步更新，动作指纹、文件指纹和实测数值保留测量时的记录。查当前行为请看[规则表](../rules.md)、[样本现状](../samples.md)和[架构说明](../architecture.md)。复现实验前请阅读[开发验证](../architecture.md#开发验证)。

## 按问题查找

| 主题 | 入口 |
|---|---|
| 客户端适配前的引擎基线 | [v0.1 归档与回归记录](reports/v0.1.md) |
| 样本与优化效果 | [早期体积和打开耗时](reports/pre-scoring-samples.md) · [压缩、规则与格式对照](reports/sample-experiments.md) |
| 首轮故障、规则 A–L 和各轮决策 | [历史台账](reports/ledger.md) · [原件打开](logs/baseline.log) · [首轮副本打开](logs/verification.log) |
| 外链缓存与打开耗时 | [第二轮对照](../research/open-time.md) · [样本 7 和 11 复查](../research/研究记录-7与11.md) |
| 外部源文件丢失 | [计算恢复研究](../research/external-source-recovery.md) |
| 清理前的实验副本 | [历史指纹、大小及可用的执行记录](archived-workbooks.csv) |

## 按阶段查找

[报告](reports)记录方法、结论和适用范围。[测量数据](measurements)保存 CSV 表格及示例计划，[日志](logs)保存运行记录和进度事件。早期数据以阶段号作为文件名前缀，后续数据按阶段分目录。报告里的历史输出目录名指当时的工作副本。

| 阶段 | 报告 | 数据与日志 |
|---|---|---|
| 1 | [架构与性能审查](reports/phase1-audit.md) | [基线](measurements/phase1-measurements.csv) |
| 2 | [按档位诊断与 XML 流式扫描](reports/phase2-results.md) | [测量](measurements/phase2-measurements.csv) · [Excel](logs/phase2-office.log) |
| 3 | [减少重复扫描和数据复制](reports/phase3-results.md) | [测量](measurements/phase3-measurements.csv) · [XLS](measurements/phase3-xls.csv) · [Excel](logs/phase3-office.log) |
| 4 | [大文件、ZIP64 和进度反馈](reports/phase4-results.md) | [测量](measurements/phase4-measurements.csv) · [XLS](measurements/phase4-xls.csv) · [大文件](logs/phase4-large.log) · [Excel](logs/phase4-office.log) |
| 5 | [Excel 打开、重算与保存](reports/phase5-results.md) | [测量](measurements/phase5) |
| 6 | [样本 12 分页预览优化](reports/phase6-results.md) | [测量](measurements/phase6) |
| 7 | [样本 8 大表扫描](reports/phase7-results.md) | [测量](measurements/phase7) · [日志](logs/phase7) |
| 8 | [同步落盘与新增样本 13–15](reports/phase8-results.md) | [测量](measurements/phase8) · [日志](logs/phase8) |
| 9 | [样本 15 空白格式保留实验](reports/phase9-results.md) | [测量](measurements/phase9) |
| 10 | [样本 15 列样式继承实现](reports/phase10-results.md) | [测量与计划](measurements/phase10) · [日志](logs/phase10) |
| 11 | [样本 13 打开性能分析](reports/phase11-results.md) | [测量](measurements/phase11) |
| 12 | [样本 13 共享公式与整列汇总](reports/phase12-results.md) | [测量](measurements/phase12) |
