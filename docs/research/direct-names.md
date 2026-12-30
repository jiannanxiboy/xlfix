# 按直接引用清理名称

2026-12-18 · [规则](../rules.md#unused-names) · [逐文件计数](../archive/measurements/direct-names/counts.csv) · [Excel 对照](../archive/measurements/direct-names/values.csv) · [核对脚本](../../tools/experiments/names/check_direct_names.py)

显式启用 `unused-names` 后，13 份 XLSX 相比默认优化多删除 **138,744 条**，合计减少 1,819,034 字节。相比[连续编号版](hidden-series.md)多删除 **43,248 条**。包括[上次剩下的 8,671 条隐藏文本](hidden-residual.md)在内，65,208 条隐藏文本常量全部移除。工作簿原件和默认发布副本未修改。样本 5、12 是 XLS，样本 8、14 分开计数，业务场景有重复。

| 样本 | 默认优化后 | 连续编号版 | 直接引用版 | 较上一版多删除 |
|---|---:|---:|---:|---:|
| 1 | 3 | 2 | 1 | 1 |
| 2、3、4 合计 | 6 | 3 | 0 | 3 |
| 6 | 0 | 0 | 0 | 0 |
| 7 | 35,148 | 6,689 | 80 | 6,609 |
| 8 | 32,110 | 10,509 | 17 | 10,492 |
| 9 | 23 | 23 | 8 | 15 |
| 10 | 32,018 | 9,912 | 19 | 9,893 |
| 11 | 4,573 | 2,846 | 116 | 2,730 |
| 13 | 10 | 10 | 10 | 0 |
| 14 | 32,110 | 10,511 | 17 | 10,494 |
| 15 | 3,030 | 3,030 | 19 | 3,011 |
| **合计** | **139,031** | **43,535** | **287** | **43,248** |

## 保留的 287 条

- 281 条是以定义名称存储的 Excel 原生功能字段，包括打印区域、打印标题和筛选范围。按完整内置标识识别。
- 样本 1 的单元格公式直接使用了 1 条工作簿名称。
- 样本 9 的查询表绑定了 5 条局部名称，其中 1 条由两组共用的 `query-range` 修复补入。其余 4 条沿工作表、表格和查询表的关系解析。两个工作表上的同名绑定分别保留。

引用追踪以使用者为起点。只有被入口访问的名称公式才能继续保护下游。上轮 6 条出现在名称公式操作数中的隐藏文本，此次均未找到通向这些公式的使用入口。即使名称之间互相引用，也会一并清理。工作簿中的纯文本、缓存、隐藏标志、拼写片段、编号、编码与配置外观均不构成保留依据。

## 已确认的影响

样本 8、9、11、14 中，32 条隐藏文本原来可以组成 5 份配置，另有 1 个 JSON 对象。可选清理后这 33 条均已删除，无法再从名称表还原。原先识别出的 12 条疑似设置也被移除。未连接加载项或外部系统验证业务行为。默认优化保留这些记录。

[独立核对](../../tools/experiments/names/check_direct_names.py)比较了默认和可选输出的 ZIP 部件顺序和压缩内容。`xl/workbook.xml` 只减少了计划数量的定义，其他部件一致。内容还原仅用于评估删除的影响。最终构建重新生成的两组共 26 份文件与对照用文件逐字节一致。

对 11 对发生变化的副本，用独立 Excel 实例只读打开，禁用宏、事件和外链更新，执行完整重算。对覆盖有值、公式及内联文本单元格的矩形区域比较 `Value2`，4,028,776 个位置没有差异，公式错误两组均为 31,073 个。名称数按工作簿 XML 中的定义计算，Excel 打开时可能自动生成额外名称。每份只打开一次，不据此评估提速。

## 复现

在仓库根目录用 PowerShell 7 运行，选择新的输出目录。Excel 步骤仅用于可信本地样本。

```powershell
cargo build --release --locked
$root = ".local/runs/direct-repeat"
New-Item -ItemType Directory -Path "$root/before", "$root/after"
foreach ($file in Get-ChildItem sample -Filter 'workbook*.xlsx') {
    & ./target/release/xlfix.exe optimize $file.FullName "$root/before/$($file.Name)"
    $id = $file.BaseName.Substring(8)
    & ./target/release/xlfix.exe optimize $file.FullName "$root/after/$($file.Name)" --include unused-names > "$root/plan$id.json"
}
py -3 tools/experiments/names/check_direct_names.py --root $root --ranges
./tools/experiments/names/dead_names_excel.ps1 -Root $root -New "$root/after" -Samples 1,2,3,4,7,9,10,11,15,8,14 -Compare
```
