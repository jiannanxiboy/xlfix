# 未发现引用的名称清理 · 正式规则对照

2026-12-17 · [规则和选项](../rules.md#unused-names) · [原始实验](unused-names.md) · [默认输出清单](../repaired.csv) · [逐文件统计](../archive/measurements/unused-engine/structural-counts.csv)

> 本文记录局部常量去重纳入引擎前的实验。当前实现与复现步骤见[局部常量去重与隐藏文本研究](name-dedup.md)。

**显式启用 `unused-names` 后，13 份 XLSX 中有 8 份共多删除 231 条可见名称，合计少 3,655 字节。** 样本 5、12 为 XLS，不参与本规则。样本 8、14 按两份文件计数。`repaired/` 只发布默认优化结果。

[剩余名称分析](remaining-names.md)统计了清理后 138,800 条定义的分布，并单独验证同名同值的局部数组。

| 样本 | 默认优化后名称数 | 再启用可选规则后的名称数 | 额外删除 | 旧版额外删除 |
|---|---:|---:|---:|---:|
| 1 | 3 | 2 | 1 | 1 |
| 2、3、4 | 各 2 | 各 1 | 各 1 | 各 1 |
| 7 | 35,148 | 35,094 | 54 | 54 |
| 8、14 | 各 32,110 | 各 32,056 | 各 54 | 各 30 |
| 10 | 32,018 | 31,953 | 65 | 36 |
| 6、9、11、13、15 | 无变化 | 无变化 | 0 | 0 |

## 判断依据

[旧版](../archive/measurements/unused-engine/counts.csv)按名称前缀保护了一些定义，额外删除 154 条。[当前实现](../../crates/xlfix-core/src/xml/names/unused.rs)根据定义、属性、作用域和实际引用判断，额外删除数增加 77 条。Excel 内置名称用完整标识匹配。[改名测试](../../tests/dead_names.rs)对同一组定义替换不同名称，检查两条规则的结果一致，并检查添加查询绑定后是否保留定义。

[早期实验](unused-names.md)删除的 71,014 条中有 63,533 条隐藏短文本。已确认有文本定义承载工作簿配置，尚无证据证明这些短文本都承担该用途。现阶段统一保留文本常量，隐藏项只考虑可识别的本地 A1 地址或区域。这项保守选择与名称拼写无关。

默认 `dead-names` 在样本 7、8、10、14 分别多删除 8、4、6、4 条隐藏的纯 `#REF!`，均曾因 `solver_` 前缀保留。这四份默认输出与[复合表达式实验的副本](../archive/measurements/unused-engine/baseline.csv)逐文件 SHA-256 一致，可复用[此前的默认副本重算对照](../archive/measurements/unused-engine/default-values.csv)。样本 11 仍保留 29 条完整匹配 `Database` 的定义。

## 检查结果

- [独立检查](../../tools/experiments/names/check_unused_engine.py)核对 ZIP 部件、压缩数据、主 XML 删除位置和原件中的文本常量。删除项未检出同名引用。样本 9 的 EPM 配置仍能解码出 36,201 字节，8、14 各为 374 字节，11 为 29,860 字节。
- [Excel 重算](../archive/measurements/unused-engine/structural-values.csv)只读打开默认与可选优化的 8 对文件，禁用宏、事件和外链更新。比较 173,792 个公式单元格所在区域的 1,953,694 个位置，值差异为零，原有 2,276 个公式错误仍在。[旧版对照](../archive/measurements/unused-engine/values.csv)另存。
- 未连接真实加载项或外部数据源，未验证求解器设置、手工导航、外部调用和未来输入。各版本仅打开一次，不能据此判断性能收益。

## 复现正式规则对照

从仓库根目录用 PowerShell 7 在新目录中执行。Excel 步骤仅适用于可信样本。

```powershell
cargo build --release --locked
$root = ".local/runs/unused-engine-repeat"
New-Item -ItemType Directory -Path "$root/before", "$root/after"
foreach ($file in Get-ChildItem sample -Filter 'workbook*.xlsx') {
    & ./target/release/xlfix.exe optimize $file.FullName "$root/before/$($file.Name)"
    & ./target/release/xlfix.exe optimize $file.FullName "$root/after/$($file.Name)" --include unused-names
}
py -3 tools/experiments/names/check_unused_engine.py --root $root
./tools/experiments/names/dead_names_excel.ps1 -Root $root -New "$root/after" -Samples 1,2,3,4,7,8,10,14 -Compare
```
