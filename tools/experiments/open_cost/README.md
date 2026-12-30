# 修复副本打开耗时复测

[结论和各组口径](../../../docs/research/repaired-open-time.md) · [逐次计时](../../../docs/archive/measurements/repaired-open/timings.csv)

本目录是针对 8、11、13、14、15 号指定文件的实验工具。只在可信本地样本上使用。删公式、名称、行列或外链的对照会损坏业务语义。勿发布、回写或用这些对照替换 `repaired/`。脚本不修改引擎和原件，实验目录内可能包含完整业务数据。

从仓库根目录使用 PowerShell 7、Python 3.11+、本机桌面版 Excel 和 Windows release 构建。选择未使用过的本地目录，准备阶段可能占用数 GiB。用 `books.csv` 核对输入指纹。更换发布副本、Excel 版本或构建后需要单独注明，不能直接与本次数字相减。

测量时尽量避免并发基准。默认在检测到其他 Excel 实例时停止。若需保留已在使用的实例，可以加 `-AllowIdleExcel`。对其他实例只读取进程计数器，不连接已有工作簿。若其他 Excel 在两次快照中的进程集合变化，或其 CPU 增量合计超过所测时长的 5%（按单核计），该次单独写入 `*-overlap.csv`，批次结束后用 `-Resume` 补测。

## 准备和校验

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$r = '.local/runs/open-cost-new'
$d = 'tools/experiments/open_cost'
if (Test-Path -LiteralPath $r) { throw 'Use a new run directory' }
cargo build --release --locked
py -B -m unittest discover -s $d
py -B "$d/inventory.py" --root $r
Copy-Item -LiteralPath target/release/xlfix.exe -Destination "$r/xlfix.exe"
py -B "$d/probes.py" --root $r --log core --samples 8 11 14 15 --groups PACK LINKROWS SLIM CACHE EMPTY BLANKS
py -B "$d/probes.py" --root $r --log added --samples 8 14 15 --groups NOCHAIN
py -B "$d/probes.py" --root $r --log eleven --samples 11 --groups NO12 NO37
py -B "$d/probes.py" --root $r --log fifteen --samples 15 --groups TAIL5
py -B "$d/probes.py" --root $r --log engine --samples 8 11 14 15 --groups CURRENT UNUSED
py -B "$d/probes.py" --root $r --log extra --samples 8 11 14 --groups DEAD
py -B "$d/probes.py" --root $r --log names --samples 8 14 --groups ARRAY TEXT BROKEN
py -B "$d/probes.py" --root $r --log heavy --samples 13 --groups CURRENT PACK NOCHAIN CACHE EMPTY NO3 NO10_15 REST
py -B "$d/probes.py" --root $r --log both --samples 8 11 14 --groups BOTH
py -B "$d/probes.py" --root $r --log lookup --samples 13 --groups LOCAL3 BOUND3
py -B "$d/probes.py" --root $r --log layout --samples 15 --groups BARE5 SHORT5 HALF5 SPAN5 HEIGHT5 FIXED5 COLS5 HALFCOLS5 XF5 BOTH5
py -B "$d/probes.py" --root $r --log sheet11 --samples 11 --groups EMPTY12 EMPTY20 EMPTY37 ROWS20 CELLS20
py -B "$d/probes.py" --root $r --log meta --samples 8 11 14 --groups META SHELL
py -B "$d/probes.py" --root $r --log formula11 --samples 11 --groups ARRAY12 SHARED12 XLOOK37 IFS37
py -B "$d/probes.py" --root $r --log simple --samples 13 --groups KEY3 CONST3 NO10 NO15 REST10 REST15
py -B "$d/probes.py" --root $r --log interaction --samples 8 14 --groups TRIM TRIMSLIM
py -B "$d/probes.py" --root $r --log dimensions --samples 15 --groups FLAT5 MASK5 WIDTH5
py -B "$d/probes.py" --root $r --log focus11 --samples 11 --groups EDGE12 WIDE12 BLANK12 NO12_37 EMPTY12_37 REST12 ONLY12
py -B "$d/probes.py" --root $r --log split --samples 15 --groups SPLIT5 SPLITTAIL5
py -B "$d/probes.py" --root $r --log bounds --samples 15 --groups FIRST5 MID5 LAST5 LASTTAIL5 DENSE5 EVEN5
py -B "$d/probes.py" --root $r --log partition --samples 11 --groups EMPTY9_10 OTHER34 ONLYPAIR
py -B "$d/probes.py" --root $r --log sections --samples 11 --groups FIRST8 ACTIVE7 MID8 NEXT7 LAST11 NOOTHER REST34
py -B "$d/probes.py" --root $r --log sparse --samples 11 --groups ONLY34 ROW34 BLANK34 ONE34 ROWS34 PLAIN34 META34 SHELL34
py -B "$d/probes.py" --root $r --log format11 --samples 11 --groups COUNT11 FACE11 FONT11 BASEXF11 NUMBER11 ALIGN11 WRAP11 PAINT11 SAME11 PLAINSMALL PLAIN12 PLAIN37 PLAINALL
py -B "$d/probes.py" --root $r --log height11 --samples 11 --groups NOWRAP NOSHRINK PIN34 PIN32 PINREST STORED34 ADDHT34
py -B "$d/probes.py" --root $r --log wrapcheck --samples 8 14 15 --groups NOWRAP
py -B "$d/probes.py" --root $r --log clusters11 --samples 11 --groups XFEARLY XFMID XF32 XFLATE XFREST XFOTHER EXCEPT32
py -B "$d/probes.py" --root $r --log wrapnames --samples 8 14 --groups TRIMWRAP
```

`inventory.py` 只从已发布副本复制输入并核对清单。各表按 `workbook.xml` 的顺序从 1 计数，核对工作表关系与部件编号。统计针对这几份文件的 XML 写法，`empty_cells` 为自闭合 c 元素，`bodies` 为带文本的 f 元素，`external_tokens` 为公式文本中方括号数字的出现次数。计数不代表外部访问次数。工作簿清单中的名称数按 XML 统计，Excel 运行时的名称数另记在逐次表中。

`probes.py` 以解压后的部件为单位校验。命令行规则组读取 `sample/` 中与清单匹配的原件，其他组从固定输入生成。每组的记录保存在 `changes-*.csv`。不要用 Python 的 `-O` 关闭断言。仅复测基线时只需执行 `inventory.py` 和下一节的 modes 命令。

## 逐个打开

默认三轮，指定 `-Rounds 5` 时五轮，第二轮反向并轮换起点。每次单独启动 Excel 进程，关闭时不保存，等待退出后才继续。只量 `Workbooks.Open` 调用。先开空白簿的组在调用前设置计算模式。普通计算、强制全算及首轮抽查都在调用返回后另做。计时中断时，先确认上一实例已退出，给同一命令追加 `-Resume` 可跳过有完整计时记录的轮次。若抽查日志已写入而计时未写入，请为该批使用新日志名。

```powershell
& "$d/measure.ps1" -Root $r -Log modes -Samples 8,11,13,14,15 -Calculate
& "$d/measure.ps1" -Root $r -Log contrast -Samples 15,11,8,14,13 -Contrast -Rounds 5
& "$d/measure.ps1" -Root $r -Log layout -Samples 15 -Groups PACK,BARE5,TAIL5,COLS5,BOTH5,HALF5,HALFCOLS5,XF5,SPAN5,HEIGHT5,FIXED5,SHORT5 -Audit -Rounds 5
& "$d/measure.ps1" -Root $r -Log sheetload -Samples 11 -Groups PACK,EMPTY12,EMPTY20,EMPTY37,ROWS20,CELLS20,NO12,NO37,ARRAY12,SHARED12,XLOOK37,IFS37 -Audit
& "$d/measure.ps1" -Root $r -Log warm -Samples 8,14 -Groups CURRENT,BOTH,WARM_CURRENT,WARM_BOTH,WARM_DEAD,WARM_UNUSED,WARM_PACK,WARM_SLIM,WARM_CACHE,WARM_EMPTY,WARM_META,WARM_SHELL -TraceCpu
& "$d/measure.ps1" -Root $r -Log metadata -Samples 8,11,14 -Groups EMPTY,META,SHELL
& "$d/measure.ps1" -Root $r -Log full -Samples 11,13,15,8,14 -Groups BASE -Full
& "$d/measure.ps1" -Root $r -Log simple -Samples 13 -Groups PACK,CONST3,KEY3,LOCAL3,BOUND3,NOCHAIN,NO3,NO10,NO15,NO10_15,CACHE,REST10,REST15,REST -Audit
& "$d/measure.ps1" -Root $r -Log interaction -Samples 8,14 -Groups PACK,TRIM,SLIM,TRIMSLIM,WARM_PACK,WARM_TRIM,WARM_SLIM,WARM_TRIMSLIM -TraceCpu
& "$d/measure.ps1" -Root $r -Log paths -Samples 13,11,15,8,14 -Groups PUBLISHED,BASE -Rounds 5
& "$d/measure.ps1" -Root $r -Log dimensions -Samples 15 -Groups PACK,FLAT5,MASK5,WIDTH5,COLS5,TAIL5,BOTH5 -Audit -Rounds 5
& "$d/measure.ps1" -Root $r -Log focus11 -Samples 11 -Groups PACK,EDGE12,WIDE12,BLANK12,NO12_37,EMPTY12_37,CACHE,REST12,ONLY12,EMPTY,WARM_PACK,WARM_CACHE,WARM_EMPTY -Audit -Rounds 5
& "$d/measure.ps1" -Root $r -Log split -Samples 15 -Groups PACK,SPLIT5,TAIL5,SPLITTAIL5 -Rounds 5 -Audit
& "$d/measure.ps1" -Root $r -Log bounds -Samples 15 -Groups COLS5,FIRST5,MID5,LAST5,DENSE5,EVEN5,FLAT5,LASTTAIL5,BOTH5 -Rounds 3 -Audit
& "$d/measure.ps1" -Root $r -Log partition -Samples 11 -Groups PACK,EMPTY12,EMPTY37,EMPTY9_10,EMPTY20,OTHER34,ONLYPAIR,EMPTY12_37,EMPTY
& "$d/measure.ps1" -Root $r -Log sections -Samples 11 -Groups PACK,FIRST8,ACTIVE7,MID8,NEXT7,LAST11,NOOTHER,OTHER34,CACHE,REST34
& "$d/measure.ps1" -Root $r -Log sparse -Samples 11 -Groups EMPTY,ONLY34,ROW34,BLANK34,ONE34,ROWS34,PLAIN34,META,META34,SHELL,SHELL34
& "$d/measure.ps1" -Root $r -Log format11 -Samples 11 -Groups PACK,COUNT11,FACE11,FONT11,BASEXF11,NUMBER11,ALIGN11,WRAP11,PAINT11,SAME11,PLAINSMALL,PLAIN12,PLAIN37,PLAINALL -TraceCpu
& "$d/measure.ps1" -Root $r -Log height11 -Samples 11 -Groups PACK,NOWRAP,NOSHRINK,WRAP11,PIN34,PIN32,PINREST,STORED34,ADDHT34 -CheckRows -TraceCpu
& "$d/measure.ps1" -Root $r -Log wrapcheck -Samples 8,14,15 -Groups PACK,NOWRAP
& "$d/measure.ps1" -Root $r -Log clusters11 -Samples 11 -Groups PACK,XFEARLY,XFMID,XF32,XFLATE,XFREST,XFOTHER,EXCEPT32,NOWRAP -CheckRows
& "$d/measure.ps1" -Root $r -Log wrapnames -Samples 8,14 -Groups PACK,NOWRAP,TRIM,TRIMWRAP,WARM_PACK,WARM_NOWRAP,WARM_TRIM,WARM_TRIMWRAP -TraceCpu
```

## 汇总和离线复核

```powershell
py -B "$d/summarize.py" --root $r --logs modes contrast layout sheetload warm metadata full simple interaction paths dimensions focus11 split bounds partition sections sparse format11 height11 wrapcheck clusters11 wrapnames --target "$r/summary"
py -B "$d/summarize.py" --check "$r/summary"
# 无业务数据也能重算已归档的中位数
py -B "$d/summarize.py" --check docs/archive/measurements/repaired-open
```

归档前重算所有被测包的 SHA-256。复核脚本检查每组轮次、其他 Excel 进程快照、只读状态、表数、计算模式和状态，重算中位数。离线复核以公开的统计记录为输入，不能替代对私有工作簿的重新测量。

`locations.csv` 列出 11、13 号关键公式所在的表序、列、首行、末行、连续区间数和总数。中间可能有间断。脚本另按整张表统计，核对这两种计数。此表不含函数参数或单元格值。

`formats.csv` 记录 11 号各组的样式表和工作表校验值、显式样式编号、换行和行高标志。工作表总哈希使用按表序拼接的 48 个解压 XML 的 SHA-256 二进制摘要，再取 SHA-256。`styled_wrap` 和 `styled_shrink` 只按单元格上显式的 `s` 索引到的 cellXfs 计数，不含默认样式推断。`heights.csv` 为首轮 Open 后 Excel 实际返回的行高、换行等，不含文本。`PIN` 系列给指定行固定高度，会改变录入后的自动排版。

在 `clusters11` 中，先按 34 张小表中显式使用换行格式的情况分组，再逐组把 `wrapText="1"` 置为 0。格式可在小表之外被引用。`wrap_off_sheets` 记录全簿中显式引用这些被关闭格式的表序，`wrap_off_cells` 为相应记录数。`changed_offsets` 只在样式 XML 等长时统计不同字节的位置数。

`rebuild.csv` 只记录本次运行期间两个后续 release 构建独立生成的结果。复测不需要这两个构建。若实验根目录中另有 `rebuild/check.csv` 或 `verification/check.csv`，汇总程序在合并前检查该目录的可执行文件和输出指纹。

`pairs.csv` 以同一批次和轮号配对，正数表示减时。`difference_ms` 是两组各自中位数之差，`paired_median_ms` 为逐轮差值的中位数，`faster` 是变体更快的轮数。

`columns.csv` 中的两个 SHA-256 分别覆盖逐列展开后的全部 16,384 组属性（去掉范围端点，以换行分隔）、第 5 张表的 sheetData 内容。归档及离线检查均会核对等价的分段对照。`overlap.csv` 为另有 Excel 活动的排除记录，不进入统计。

`cpu.csv` 的 samples 列为经过毫秒数与 Excel 累积 CPU 毫秒数，格式为 `经过/CPU`。采样线程在 Open 前启动，每次等待 25 ms，实际间隔取记录值。最长相邻连续不增长时间只表示采样未见 CPU 累积增加，无法据此辨别等待原因或具体函数。
