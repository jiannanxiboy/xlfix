# 第十二阶段 · workbook13 共享公式与整列汇总

**结论已归档。** 不采用需要新增定义名称的加速方案。下文的 NAMED 和 NAMED_SHARED 仅保留为对照证据，不列为默认或可选修复候选。原件的打开耗时仍然存在。

2026-12-16，Windows，Excel 16.0 Build 20625。[第十一阶段](phase11-results.md)的 PACK 是重压缩对照，解压部件与原件一致。下列计时单位为毫秒。单独创建 Excel 实例，禁用宏、事件、链接更新，普通只读打开，沿用样本的手动计算模式。未下载或补充任何外部源文件。对照改写仅在 target 的副本执行，未改 Rust 引擎。

## 1. 从 64 个单元格缩小到 2 个

在第十一阶段 EMPTY 上恢复第 6 张表前 66 行（含原有样式、数据和其他普通外部公式），不放回计算链。保留第 3 个外部链接的原始缓存和原工作簿结构。将 A3:A4 的两个同型 VLOOKUP 改成一个共享组即可复现错误。除明确的变量外，第一格写出完整主公式，第二格仅引用同一共享索引，缓存不变。

| 改动 | Excel 普通打开 |
|---|---|
| 不改共享写法的对照 CONTROL | 成功 |
| 直接外部引用，分别共享 64 格或 2 格 | 失败 |
| 2 格分别测试给外部表名加引号、B:C 改为 B1:C338、移除结果缓存 | 三组均失败 |
| 同一张表、不带表名的 B:C | 成功 |
| 显式写当前表名或同簿另一张表名 | 两组均失败 |
| 不用 VLOOKUP，只在共享公式中直接引用外部单元格 | 失败 |
| 用工作簿定义名称指向本表、另一张表或外部表，主公式只引用名称 | 三组均成功 |
| 用同一外部名称、保留普通公式 | 成功 |

[第一批](../measurements/phase12/shared-open-check.csv)和[第二批](../measurements/phase12/scope.csv)只验证打开兼容性，每组一次。失败均返回 0x800A03EC。更改查找目标和区域边界的组不用于判断业务结果。未检验其他版本 Excel。结合第十一阶段已排除对照包本身无法打开、共享索引顺序是唯一原因等解释。

最窄的实测结论是，这份样本中，直接写在共享主公式里的带表名引用触发了失败。经过工作簿名称引用时能打开。微软的 [CellFormula 文档](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.spreadsheet.cellformula?view=openxml-3.0.1)说明共享公式要求 R1C1 表达一致。另一个相关线索来自微软 [XLSB 的 SharedParsedFormula](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xlsb/df3e5e48-79c0-4f9a-8ddc-15e8b52a1974)，其中列出不允许的 PtgRef3d、PtgArea3d 等标记。该规则针对二进制格式，不能直接证明 Excel 对 XLSX 的内部实现或所有带表名公式必然失败。

## 2. 完整工作簿交叉对照

仅处理第 6、8、9、10、15 张表中直接匹配的 1,209,697 个 VLOOKUP，均指向外部链接 3 的绝对整列，查找键为同行相对引用，精确匹配。用两个工作簿级名称 `_xlfix_ref_bc`、`_xlfix_ref_b` 分别引用原 B:C、B:B。名称原先均不存在。外部关系、外部缓存、计算链、公式缓存、样式和计算模式不变。[改写记录](../measurements/phase12/named.csv)

- NAMED 仅用名称替换查找区域，仍逐格写普通公式。
- NAMED_SHARED 在同样的名称替换上按相邻同型公式共享，单组最多 64 行。这一组使用第十一阶段 ORDERED 的分组，1,206,709 个单元格进入 23,945 个共享组，其余 2,988 个保留普通公式。替换发生在 26,933 条主公式或普通公式正文上。
- 开发脚本在替换后还原名称并逐字节比较。共享分组在第十一阶段已经过逐格展开核对。另检查原始部件、改写边界和公式以外的工作表内容。正式引擎不执行这些统计。

[三轮轮换次序下的独立实例打开记录](../measurements/phase12/name-open.csv)。完整重算只在各组第一轮执行一次，不加入打开计时。

| 组 | 三轮打开 | 中位数 | 相对 PACK | 另行完整计算 |
|---|---|---:|---:|---:|
| PACK | 21,621 / 22,169 / 22,854 | 22,169 | 基准 | 7,506 |
| NAMED | 17,651 / 16,353 / 16,436 | 16,436 | 降低 25.9% | 7,667 |
| NAMED_SHARED | 11,999 / 11,417 / 11,709 | 11,709 | 降低 47.2% | 7,827 |

只把外部范围改成名称，打开中位数减少 5,733 ms。在此基础上改用共享公式，又减少 4,727 ms。两个对照均未显示完整重算提速。这里按同批、同压缩方式的 PACK 计算降幅，不能将它与上一阶段原件计时直接相减。原件 67,320,066 字节，实验包 68,316,714 字节，后者略大。

首轮在刚打开时和 [CalculateFull](https://learn.microsoft.com/en-us/office/vba/api/excel.application.calculatefull) 后，按坐标比较 Excel 读出的 [Value2](https://learn.microsoft.com/en-us/office/vba/api/excel.range.value2)。涵盖汇总表 A1:CS354 与五张明细表的 10 列（第 6 张 A/U，第 8、9 张 A/P，第 10、15 张 A/R），每次 1,273,584 个位置。两组与同阶段 PACK 的[逐表差异数](../measurements/phase12/name-values.csv)均为零。包含原有错误值，数值一致不代表外链有效或原有错误已修复。

**重存和编辑**　重新从未经编辑的实验包打开，用 [SaveCopyAs](https://learn.microsoft.com/en-us/office/vba/api/excel.workbook.savecopyas) 另存，再在同一实例打开。单次保存 9,241 ms，重开 10,029 ms。确认 2 个新增名称仍在，计算模式仍为手动。随后在各自独立的对照和重存副本中，交换第 6 张表 D3 与 D35 的既有查找键，覆盖共享组的主格 A3 和组内格 A35，强制全算。两格结果都随输入变化。重开、完整计算、编辑后再次完整计算三个阶段，每次 1,273,584 个位置均与相同操作的对照一致。[另存记录](../measurements/phase12/roundtrip.csv) · [逐表结果](../measurements/phase12/roundtrip-values.csv)。只保存无编辑的实验副本，未保存更改查找键后的结果。

## 3. 汇总表 SUMIFS

全表 10,108 个单元格中共有 26,618 次调用，均使用两个条件。独立使用原布局的 PACK，在完整重算后轮换次序，按列分别对第 6–342 行执行三次 [Range.Calculate](https://learn.microsoft.com/en-us/office/vba/excel/concepts/excel-performance/excel-improving-calculation-performance)。每列 337 个公式，取中位数。[分列原始记录](../measurements/phase12/columns.csv)

| 样本列 | 每格 SUMIFS 次数 | 区域计算 ms |
|---|---:|---:|
| F、L | 2 | 841.68 / 834.65 |
| T | 3 | 951.11 |
| H | 4 | 813.85 |
| G、I | 0 | 1.06 / 1.25 |

含 SUMIFS 的列明显更慢。各列读取的明细表与条件不同，不宜按调用次数线性外推，也不能直接折算成全簿重算时间。

对同一批汇总公式做两个独立实验。SWAP 依据微软的[多条件计算性能建议](https://learn.microsoft.com/en-us/office/vba/excel/concepts/excel-performance/excel-tips-for-optimizing-performance-obstructions)，对调两个条件及相应的条件范围。BOUND 保持原顺序，将第 6、8、9、10、14、15 张表的整列引用分别限定在第 1 行到 63,159、81,804、19,329、267,363、1,561、187,968 行。未更改其他公式、计算链或数据。

| 组 | 打开一次 | 同一实例完整重算三次 | 计算中位数 |
|---|---:|---|---:|
| PACK | 19,779 | 7,619 / 7,239 / 6,975 | 7,239 |
| SWAP | 21,689 | 8,417 / 7,624 / 7,551 | 7,624 |
| BOUND | 19,953 | 7,374 / 7,319 / 7,171 | 7,319 |

[原始记录](../measurements/phase12/summary.csv)中三组打开及全算后，汇总表 34,338 个位置均与对照一致。试验固定顺序，部分测量与小样本检查、生成其他副本重叠，数百毫秒差距不足以证明必然变慢，但没有看到稳定的加速。

**追加反例**　在第 14 张表原末行之后，用汇总表 E2、C6 的现有值填入 A1562、Q1562，K1562 填入 1,000。汇总表 F6 的原公式采用负号，重新计算该格时应减少 1,000。随后用自动筛选隐藏该行，再取消筛选。三个状态下 PACK 与 SWAP 均减少 1,000，BOUND 均无变化。[追加与筛选记录](../measurements/phase12/append.csv)证明固定末行会漏算，且对本样本，按筛选可见性排除数据同样会改变结果。仅在临时内存副本测试，不保存追加记录。

## 4. 产品判断与复现

性能优化应尽可能保持用户可见的公式、引用关系及工作簿逻辑结构不变。两组名称实验都引入两个工作簿级名称，并把直接外部引用改为经名称间接引用。即使本机对照结果一致，仍不符合这一原则。停止这条路线的验证，保留原公式、引用和计算模式。

本轮归档前的实验副本为直接复制的 NAMED_SHARED 实验包，未经过 Excel 重存或注入测试值。公开记录编号为 `b01886a704a5a29a1433bab49d5fe6cff4e12232ab8df137a52f904bb93bb484`。实验包均已清理，仅保留[指纹及测量记录](../archived-workbooks.csv)。

在仓库根目录使用 PowerShell 7 和 Python 3。需要第十一阶段生成的 PACK、EMPTY、ORDERED。使用新的 .local/runs/phase12 目录。仅在可信本地样本上运行，实验脚本读写完整部件，内存和统计开销仅限开发环境。

```powershell
$phase12 = Join-Path ($env:XLFIX_RUNS ?? '.local/runs') 'phase12'
py tools/experiments/phase12/phase12_mini.py
py tools/experiments/phase12/phase12_scope.py
./tools/experiments/phase11/phase11_probe.ps1 -Root $phase12 -Groups CONTROL,EXT64,EXT2,LOCAL,QUOTED,BOUNDED,NOCACHE
./tools/experiments/phase11/phase11_probe.ps1 -Root $phase12 -Groups SELF,OTHER,EXTDIRECT,EXTNAME,BOOKNAME,SHEETNAME,NORMALNAME -Log scope
py tools/experiments/phase12/phase12_formulas.py
./tools/experiments/phase12/phase12_calc.ps1
py tools/experiments/phase12/phase12_names.py
./tools/experiments/phase12/phase12_compare.ps1
./tools/experiments/phase12/phase12_roundtrip.ps1
py tools/experiments/phase12/phase12_check.py
```
