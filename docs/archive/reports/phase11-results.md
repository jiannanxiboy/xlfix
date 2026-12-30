# 第十一阶段 · workbook13 打开时间对照

2026-12-16，Windows，本机 Excel 16.0 Build 20625。**原件采用手动计算。约 20.55 秒的打开时间中，最值得关注的是公式加载和大表数据读取。** 主动强制重算另需约 7.43 秒。没有证据支持把删除样式、删除计算链、把公式转为缓存值或改写外部共享公式纳入修复引擎。四档继续按原计划处理。

## 1. 样本与实验方法

[工作表清单](../measurements/phase11/sheets.csv)按 sheetN.xml 记录。16 张工作表共有 622,053 行记录、10,311,973 个单元格、9,025,091 个值标签和 1,241,029 个公式。值包含公式结果。共享字符串引用 5,918,646 次，表中有 312,120 个独立项目。第 10、15 张表合计 6,688,529 个值和 910,940 个公式。表序号与 calcChain 中工作表 ID 通过 workbook.xml 对照。公式文本计数只涵盖写出正文的公式，不把共享公式从属格重复计为正文。

- 每次打开均创建单独的 Excel 实例，禁用宏、事件和提示，以 Workbooks.Open(path, 0, true) 普通只读打开。禁用工作簿链接更新，无主动修复或保存。计时只含 Open 调用。原件为逐字节副本，核对过 SHA-256。
- 原件测三轮。另七组循环轮换起始组，每组三轮。均使用同一 Python ZIP 压缩设置，PACK 作为所有改动组的对照。手动模式均为 -4135，打开后计算状态均为 0。第一轮在计时后检查各表 CountA 总和，与应保留的值数量一致。各组共用原 sharedStrings、工作簿计算设置和外链部件。
- 以下均为本机墙钟时间。部分轮次与生成其他实验文件或静态分析重叠。每组仅三轮，存在缓存、调度及 Excel 进程差异。相邻组中位数之差用于估计改动的影响，包含 ZIP、XML 体积和 Excel 内部处理变化，不能当作函数级采样结果。

## 2. 打开时间分解

[逐轮记录](../measurements/phase11/open.csv) · [包大小及中位数](../measurements/phase11/contrast.csv) · [原件及重算记录](../measurements/phase11/calc-BASE.csv)

| 组 | 相对上游的改动 | 打开中位数 ms | 三轮范围 ms |
|---|---|---:|---:|
| BASE | 原件副本 | 20,549 | 20,470–21,463 |
| PACK | 原始部件重新打包 | 20,575 | 20,529–20,740 |
| NAMES | PACK 仅保留 4 个被 cellXfs 引用的基础样式及对应名称 | 20,404 | 20,287–20,663 |
| CHAIN | PACK 仅移除计算链部件及对应关系、内容类型 | 22,076 | 20,462–22,084 |
| CACHE | CHAIN 再移除所有单元格公式节点，保留缓存、类型和样式 | 9,277 | 9,109–9,478 |
| PLAIN | CACHE 再移除单元格 s 属性，保留行列属性、单元格和样式表 | 8,542 | 8,241–8,833 |
| REST | PLAIN 再清空第 10、15 张表的 sheetData | 3,147 | 3,107–3,254 |
| EMPTY | 清空全部 sheetData，保留共享字符串、样式表、视图和其他外围结构 | 850 | 829–858 |

沿 PACK → CACHE → PLAIN → EMPTY 逐步比较，四项合计 20,575 ms。NAMES 和 CHAIN 是独立旁支，不能再加到下表。

| 观察项 | 比较方法 | 差额 ms | 占 PACK |
|---|---|---:|---:|
| 公式与计算链加载的净影响 | PACK − CACHE | 11,298 | 54.9% |
| 单元格显式样式标记的影响 | CACHE − PLAIN | 735 | 3.6% |
| 行记录、值、空格与字符串索引等数据加载 | PLAIN − EMPTY | 7,692 | 37.4% |
| 留存的包结构、共享字符串表等 | EMPTY | 850 | 4.1% |

**公式加载**　在同样无计算链的条件下，CHAIN 比 CACHE 多 12,799 ms。保留原计算链的 PACK 反而比 CHAIN 快 1,501 ms，第三轮二者差异很小。微软说明[计算链记录上次计算的顺序，并不包含依赖树](https://learn.microsoft.com/en-us/office/open-xml/spreadsheet/working-with-the-calculation-chain)。所以这里只能说删链没有稳定收益。打开时保留公式涉及读取、解析和建立依赖等工作，无法用本次差额继续精确拆分。微软的[公式与缓存值说明](https://learn.microsoft.com/en-us/office/open-xml/spreadsheet/working-with-formulas)解释了为何可以保留 v 节点作对照。CACHE 永久失去原公式及后续计算能力。

**数据加载**　第 10、15 张表单独贡献 PLAIN − REST 的 5,395 ms，约占行数据差额的 70.1%。其余表约 2,297 ms。EMPTY 仍含完整[共享字符串表](https://learn.microsoft.com/en-us/office/open-xml/spreadsheet/working-with-the-shared-string-table)，850 ms 不能单独解释为 Excel 固定开销。REST 与 EMPTY 删除了数据，仅用于测量。

**样式处理**　styles.xml 里有 9,917 个命名样式、9,917 个[基础格式](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.spreadsheet.cellstyleformats?view=openxml-3.0.1)，但只有 105 个[单元格格式](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.spreadsheet.cellformats?view=openxml-3.0.1)，后者仅引用基础索引 0–3。NAMES 移除 9,913 个样式名称及相应基础格式，Excel Styles.Count 从 9,962 降到 49，打开中位数只差 171 ms，测试区间重叠。删除用户可复用的样式没有充分理由。另一条对照移除 7,963,119 个显式单元格样式引用，节省 735 ms，包含 XML 缩减和空白格处理变化，且会改变显示。两项不可相加。

## 3. 真正的公式计算发生在何时

原件 calcPr 为 manual，calcId 为 191029，与本机 Excel 计算版本一致。每轮在原件副本打开后，依次计时 [Calculate](https://learn.microsoft.com/en-us/office/vba/api/excel.application.calculate) 和 [CalculateFull](https://learn.microsoft.com/en-us/office/vba/api/excel.application.calculatefull)。每次仅存在这一本工作簿，错误计数在计时之外。全部结果关闭时丢弃。

| 操作 | 第一轮 ms | 第二轮 ms | 第三轮 ms | 中位数 ms |
|---|---:|---:|---:|---:|
| 打开 | 20,549 | 21,463 | 20,470 | 20,549 |
| 无编辑时普通计算 | 2 | 0 | 0 | 0 |
| 强制完整计算 | 7,305 | 7,431 | 8,324 | 7,431 |

0 ms 表示不到计时器的整毫秒。没有证据表明正常打开执行了这次完整重算。普通计算接近零也不说明公式本身廉价。已有其他工作簿、自动计算或更新外部链接时的表现未经本次实验验证。

另用一个独立副本对 11 张含公式的表分别执行三轮 [UsedRange.Calculate](https://learn.microsoft.com/en-us/office/vba/excel/concepts/excel-performance/excel-improving-calculation-performance)，轮换次序。[原始记录](../measurements/phase11/ranges.csv)显示第 1 张表仅 26,062 个公式，区域计算中位数却达 22,691.59 ms，范围 12,702.31–23,878.36 ms。第 10、15 张表分别为 1,172.99 和 855.62 ms。区域计算只处理区域内的依赖，测后全局状态为 2，且各次复用同一实例。这些时间不能相加或折算为完整重算占比。

第 1 张表有 10,108 条含 SUMIFS 的公式正文，共出现 26,618 次 SUMIFS 调用。这 10,108 条正文均可匹配整列引用。后续应优先对这张表按公式组定位，区分整列条件汇总、其他查找及跨表依赖。当前尚未证明改写求和范围能保留新增数据、筛选及重算结果。

## 4. 已有错误与共享公式反例

原包中可直接匹配到 1,213,942 条包含 VLOOKUP 的公式正文，均含整列查找引用。原 XML 有 629,731 个错误值，其中 1 个是常量。其余 629,730 个公式错误包括 629,281 个直接引用第 3 个外部工作簿的 VLOOKUP 缓存 #N/A、20 个其他 #N/A、429 个 #REF!。[逐表统计](../measurements/phase11/errors.csv)与 Excel 刚打开时的公式错误总数一致。三轮普通计算和完整重算后总数均未增加。总数一致不能证明逐格内容不变，也无法据此区分查无匹配、源数据或外部缓存问题。

按微软[共享公式的相对引用语义](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.spreadsheet.cellformula?view=openxml-3.0.1)，仅在同列、同一行相对查找键、相同外部绝对列和相同查找条件下，尝试以 64 行为上限分组。第 6、8、9、10、15 张表共 1,206,709 个公式组成 23,945 组。开发脚本逐组展开，核对 Excel 打开前能还原原始 XML 字节。[分组记录](../measurements/phase11/shared.csv)

[Excel 普通打开复测](../measurements/phase11/shared-open-check.csv)中，批量共享组、改为按出现顺序分配共享索引的组、仅改变第 6 张表 A3:A66 的单组均被拒绝，返回 0x800A03EC。同一脚本中的 PACK 成功打开。单组除公式节点外保持一致。该错误码不能单独说明拒绝原因，不能外推为 Excel 不支持所有共享公式。无法确认 Excel 对该改写的求值等价性，排除作为修复动作。

## 5. 开发复现

实验脚本只针对本地可信的样本 13，要求独立的 .local/runs/phase11 实验目录。用 Windows PowerShell 7 和 Python 3 在仓库根目录运行，不要使用 Python 的 -O 模式。实验包可能缺失业务数据、公式或格式，或无法打开，不作交付使用。正式引擎不包含这些测试代码或统计工作。

```powershell
py tools/experiments/phase11/phase11_inventory.py
py tools/experiments/phase11/phase11_errors.py
py tools/experiments/phase11/phase11_prepare.py
./tools/experiments/phase11/phase11_calc.ps1
./tools/experiments/phase11/phase11_open.ps1
./tools/experiments/phase11/phase11_ranges.ps1
py tools/experiments/phase11/phase11_shared.py
py tools/experiments/phase11/phase11_order.py
./tools/experiments/phase11/phase11_probe.ps1
py tools/experiments/phase11/phase11_report.py
```
