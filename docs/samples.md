# 样本与修复效果

## 公开数据说明

公开仓库保留实测数值，省略设备型号及私有工作簿。历史记录中的工作簿、部件和动作指纹使用随机编号，相同编号表示相同内容。为兼容原有工具，字段名称和长度保持不变。这些编号不能用来校验文件。默认测试使用合成数据，复现私有样本实验需要原始文件和本地校验记录。阶段 9、11 和 12 的独立实验脚本分别从环境变量 `XLFIX_WORKBOOK15_SHA256` 或 `XLFIX_WORKBOOK13_SHA256` 读取预先核实的摘要。

[最新引擎实测](#最新引擎实测) · [各样本适用规则](#各样本适用规则) · [使用说明](../README.md) · [规则与风险](rules.md) · [单文件优化前后逐份对照](research/single-file-performance.md)

> **本次 Excel 计时（2026-12-22）**　下文的“各一次”指每轮。每份原件和副本各测 5 轮，表中列出 5 个有效耗时的中位数。原件 5 个有效轮次均无法打开时标为“失败”。
>
> 打开前 2 秒的整机 CPU 平均占用、打开期间扣除测试实例后的后台 CPU 平均占用均不超过 15%。仅统计没有其他 Excel 进程的轮次。[查看逐轮记录](measurements/latest.json)

<!-- xlfix:benchmark:start -->
## 最新引擎实测

默认 `optimize` 处理 15 份样本，体积从 464.05 MiB 变为 178.35 MiB（缩减 61.57%），引擎用时 3.889 秒，CLI 总耗时 3.997 秒。

原件中有 8 份无法正常打开，15 份副本均可正常打开。样本 7、10、13 为原样复制。

| 样本 | 工作表数 | 原件体积 | 副本体积 | 缩减比例 | 原件打开 ms | 副本打开 ms | 引擎执行 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1 | 1 | 5.24 KiB | 4.33 KiB | 17.32% | 失败 | 323 | 5 |
| 2 | 3 | 5.19 KiB | 4.19 KiB | 19.19% | 失败 | 321 | 5 |
| 3 | 1 | 110.78 KiB | 10.22 KiB | 90.78% | 失败 | 321 | 7 |
| 4 | 1 | 3.71 KiB | 3.56 KiB | 3.85% | 失败 | 325 | 5 |
| 5 | 13 | 1.49 MiB | 488.00 KiB | 67.96% | 失败 | 352 | 12 |
| 6 | 1 | 8.80 KiB | 6.39 KiB | 27.38% | 失败 | 331 | 7 |
| 7 | 46 | 67.29 MiB | 67.29 MiB | 0.00% | 10,193 | 10,214 | 325 |
| 8 | 18 | 121.07 MiB | 3.62 MiB | 97.01% | 46,228 | 2,574 | 834 |
| 9 | 15 | 887.38 KiB | 887.40 KiB | 增加 19 字节 | 失败 | 1,084 | 52 |
| 10 | 10 | 16.09 MiB | 16.09 MiB | 0.00% | 1,665 | 1,650 | 80 |
| 11 | 48 | 14.69 MiB | 13.51 MiB | 8.08% | 27,065 | 8,080 | 598 |
| 12 | 23 | 1.62 MiB | 1.62 MiB | 0.00% | 失败 | 1,895 | 8 |
| 13 | 16 | 64.20 MiB | 64.20 MiB | 0.00% | 19,950 | 19,586 | 345 |
| 14 | 18 | 121.07 MiB | 3.62 MiB | 97.01% | 48,628 | 2,574 | 883 |
| 15 | 12 | 55.53 MiB | 7.02 MiB | 87.36% | 12,839 | 4,663 | 687 |

2026-12-29 在 Windows 上使用 release 版实测。引擎和 CLI 耗时取 5 轮中位数，均不含 Excel 打开时间。

Excel 16.0.20625 在独立实例中只读打开原件和副本各一次，不计 Excel 启动时间。工作表数以副本为准。原样复制的文件内容相同，打开耗时差异属于测量波动。

Excel 打开记录沿用 2026-12-22 的实测数据。本轮逐份核对原件和副本的 SHA-256，全部一致。

样本 5 重建时会丢弃部分内容，其体积缩减不能计作无损优化收益。

<!-- snapshot-sha256: 25104bbc3d321626527c7b18deb1f7938b33670cd86779440aa270ac0473aae9 -->
<!-- xlfix:benchmark:end -->

## 各样本适用规则

下表按原件的 `diagnose` 完整诊断结果列出规则。同一规则在一份样本中只列一次，“—”表示该类没有命中。点击规则名可查看触发条件和风险。

[上方实测](#最新引擎实测)使用默认 `optimize`，执行“默认修复”和“默认优化”两列的规则。`repair` 默认只执行“默认修复”列的规则。可选优化需显式启用（如 `--include dead-names`）。

| 样本 | 默认修复 | 默认优化 | 可选优化 |
|---|---|---|---|
| 1 | [`name-ref`](rules.md#name-ref)、[`formula`](rules.md#formula)、[`link-title`](rules.md#link-title) | — | [`unused-names`](rules.md#unused-names) |
| 2 | [`name-ref`](rules.md#name-ref)、[`formula`](rules.md#formula) | — | [`unused-names`](rules.md#unused-names) |
| 3 | [`name-ref`](rules.md#name-ref)、[`formula`](rules.md#formula)、[`copies`](rules.md#copies)、[`normal`](rules.md#normal) | — | [`unused-names`](rules.md#unused-names) |
| 4 | [`name-ref`](rules.md#name-ref)、[`formula`](rules.md#formula)、[`link-title`](rules.md#link-title) | — | [`unused-names`](rules.md#unused-names) |
| 5 | [`rebuild-biff`](rules.md#rebuild-biff) | — | — |
| 6 | [`control`](rules.md#control) | — | — |
| 7 | — | — | [`dead-names`](rules.md#dead-names)、[`unused-names`](rules.md#unused-names) |
| 8 | — | [`blank-styles`](rules.md#blank-styles)、[`compact-links`](rules.md#compact-links) | [`dead-names`](rules.md#dead-names)、[`unused-names`](rules.md#unused-names) |
| 9 | [`query-range`](rules.md#query-range) | — | [`unused-names`](rules.md#unused-names) |
| 10 | — | — | [`dead-names`](rules.md#dead-names)、[`unused-names`](rules.md#unused-names) |
| 11 | — | [`compact-links`](rules.md#compact-links) | [`dead-names`](rules.md#dead-names)、[`unused-names`](rules.md#unused-names) |
| 12 | [`sst-runs`](rules.md#sst-runs) | — | [`normal-view`](rules.md#normal-view) |
| 13 | — | — | — |
| 14 | — | [`blank-styles`](rules.md#blank-styles)、[`compact-links`](rules.md#compact-links) | [`dead-names`](rules.md#dead-names)、[`unused-names`](rules.md#unused-names) |
| 15 | — | [`blank-styles`](rules.md#blank-styles)、[`compact-links`](rules.md#compact-links) | [`dead-names`](rules.md#dead-names)、[`unused-names`](rules.md#unused-names) |

样本 7 和 10 只命中可选优化，样本 13 未命中任何规则，因此默认 `optimize` 原样复制这三份文件。
