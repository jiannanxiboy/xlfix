# 连续编号的隐藏文本清理

2026-12-17 · [规则](../rules.md#unused-names) · [逐文件增量](../archive/measurements/hidden-series/counts.csv) · [配置检查](../archive/measurements/hidden-series/text.csv) · [Excel 重算](../archive/measurements/hidden-series/values.csv)

> 历史实验。后续版本已取消内容和编号筛选，见[按直接引用清理名称](direct-names.md)。

**显式启用 `unused-names` 后，相比[上一版](name-dedup.md)多删除 56,537 条隐藏文本定义，合计少 732,622 字节。** 两版各自对相同的原件执行一次。对照组已启用局部常量去重。默认优化仍保留 139,031 条定义，可选规则共减少 95,496 条，剩余 43,535 条。13 份 XLSX 的默认输出与现有正式副本逐字节一致。5、12 为 XLS，8 和 14 按两份文件计。

| 样本 | 上一版可选清理后 | 本版可选清理后 | 新增删除 | 减少字节 |
|---|---:|---:|---:|---:|
| 7 | 20,368 | 6,689 | 13,679 | 177,314 |
| 8 | 24,354 | 10,509 | 13,845 | 179,325 |
| 10 | 23,599 | 9,912 | 13,687 | 177,609 |
| 11 | 4,327 | 2,846 | 1,481 | 19,069 |
| 14 | 24,356 | 10,511 | 13,845 | 179,305 |
| 其余 8 份 | 3,068 | 3,068 | 0 | 0 |
| **合计** | **100,072** | **43,535** | **56,537** | **732,622** |

## 为什么只清理这一部分

单凭隐藏、未发现引用和短文本外观无法排除配置。[早期实验](unused-names.md)曾误删配置，且两个已确认的配置尾片完全由字母和数字组成。引擎只将简单字母数字文本中带一段十进制整数的值作为初选对象。只要这种文本能构成规范 Base64 分片，就予以保留。判断依据是字母数字字符集和长度能否被 4 整除，完整配置解码在独立审计中执行。

整簿唯一、通过属性与引用检查的初选项在各自作用域内按值的字母部分分组。只删除含至少 8 个连续不同编号的段。8 是限制短序列误删的经验门槛，没有用名称拼写或单个样本的特定代码做筛选。遇到编号重复只计一个不同值，出现断号重新计数。已引用项不会帮助其他项达到门槛。可以从诊断指标查看 `unused_names_hidden_text` 和 `unused_names_outside_series`。

原件中的 65,208 条隐藏文本保留了 8,671 条。64,179 条单个字母加数字的文本中，4,682 条兼容规范 Base64，另有重名、未构成足够长连续段等情况。路径、结构化文档、纯数字、带特殊符号的值、可见的唯一文本和隐藏的单个数值均未因此放开。此前的 63,548 条还要求全簿唯一、在已优化副本中未发现同名词，口径与这里不同。

## 检验结果与限制

- [包结构审计](../../tools/experiments/names/check_unused_engine.py)比对每对文件的 ZIP 部件、压缩内容和主 XML 精确删除区间。两版只有 5 份文件变化，增量全部为隐藏文本定义。独立重扫原件 XML、关系和 VML，没有发现被删名称的同名词。
- [配置审计](../../tools/experiments/names/audit_hidden_text.py)按作用域核对原件和输出。5 份压缩配置及 1 份 JSON 对象的 33 个分片均保留，解码内容的 SHA-256 一致。解码出的文档未发现新增删除项的名称或值作为完整词出现。样本 7、10 各有一个未能完整恢复的 gzip 流头，无法证明其中内容与所有名称无关。
- Excel 只读打开，禁用宏、事件和外链更新。5 对副本执行完整重算，比较覆盖 557,565 个公式单元格的 3,476,829 个位置，值差异为零，公式错误前后均为 20,964 个。样本 11 此前出现的外链查找波动本轮未复现。只测一轮，不据此判断性能。
- 对 13 份原件分别执行 `plan`、`apply`，结果与直接执行逐字节一致。再次对可选输出诊断，样本 7、8、11、14 分别另有 9、113、7、113 条候选，未循环删除。
- 名称表本身会改变。连续编号也可能用于加载项映射或私有配置，未验证真实外部调用、联网刷新和后续编辑。仍需显式选择此规则。

## 复核

在仓库根目录运行。以下命令使用本地保存的上一版可选输出作为对照。没有上一版副本时可单独执行配置检查，或用默认优化作为对照检查整条规则，后者的统计会包含此前的清理项。

```powershell
cargo build --release --locked
$root = ".local/runs/hidden-series-repeat"
New-Item -ItemType Directory -Path "$root/before", "$root/after"
Copy-Item .local/runs/name-dedup/after/*.xlsx "$root/before/"
foreach ($file in Get-ChildItem sample -Filter 'workbook*.xlsx') {
    & ./target/release/xlfix.exe optimize $file.FullName "$root/after/$($file.Name)" --include unused-names
}
py -3 tools/experiments/names/check_unused_engine.py --root $root
py -3 tools/experiments/names/audit_hidden_text.py --after "$root/after" --allow-series > "$root/text.csv"
py -3 -B -m unittest discover -s tools/experiments/names -p test_hidden_text.py
./tools/experiments/names/dead_names_excel.ps1 -Root $root -New "$root/after" -Samples 7,10,11,8,14 -Compare
```
