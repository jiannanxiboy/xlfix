# 开发工具

从仓库根目录运行。基础检查使用稳定版 Rust（含 rustfmt、Clippy）和 Python 3.11+。以下示例使用 PowerShell 7。实测 Python 3.13.13、olefile 0.47、xlrd 2.0.2。

## 日常检查与发布

| 操作 | 命令 | 数据及副作用 |
|---|---|---|
| 本地开发检查 | `py -B tools/ci.py` | 文档检查、格式、全目标 Clippy、默认 Rust 测试、Python 单测。基准过期会警告，GitHub Actions 加 `--strict` 后失败 |
| 加测本机样本 | `py -B tools/ci.py --samples` | 先核对完整原件集合和指纹，再运行 release 样本测试 |
| 仅运行样本及合成测试 | `cargo test --release --locked --features sample-tests` | 读取 `sample/`，在临时目录写出 |
| 确认发布副本与本次实测一致 | `py -B tools/refresh.py --check` | 只读校验源码、文档、原件及副本指纹、文件集合、大小、规则和压缩方式。需要完整的 `sample/` 与 `repaired/` |
| 核对已有副本 | `py tools/check.py` 和 `py tools/check_links.py` | 只读原件和 `repaired/`，均可另传副本目录 |
| 刷新整批副本 | `py tools/refresh.py` | 校验后替换 `repaired/` 和 `docs/repaired.csv`。`blank-styles` 已默认启用 |
| Excel 打开及运行验证 | `./tools/verify.ps1`、`./tools/runtime.ps1` | 仅用于可信文件，需要本机 Excel |
| 资源限制与大表 | `py tools/check_large.py --dense` | 64 位 Windows Python，先 `cargo build --release --locked`。加 `--zip64` 前预留至少 10 GiB |
| 空白样式逐格核验 | `py -B tools/check_blanks.py` | 比对样本 8、14、15 和 `repaired/`，可另传副本目录 |
| 内存和重放对照 | `py -B tools/check_columns.py` | 在 128 MiB 限制内，用样本 15 原件核对 `repair`、`apply` 和 `optimize` 的输出、缓存复用和进度 |
| 修复扫描性能 | `py -B tools/bench_compression.py --scope repair --before .local/before.exe --rounds 5 --require-identical > target/repair.csv` | 对同一份原件交替执行新旧版。`diagnosed_ms` 包含指纹和诊断，`engine_ms` 还包括复核、写出和同步。逐轮比较策略、动作及副本 SHA-256，任一不同即失败。去掉 `--scope repair` 可对照默认优化 |
| 优化效果和耗时 | `py -B tools/bench_compression.py --rounds 3 > target/timings.csv` | Windows 下只使用 `sample/` 中与 `docs/repaired.csv` 文件名和 SHA-256 一致的原件。加 `--before .local/before.exe` 交替运行新旧版本，加 `--keep 新目录` 保留首轮新版输出 |
| Excel 格式核验 | `./tools/experiments/blank_styles.ps1 -Root .local/runs/formats -Roundtrip` | 比较原件与 `repaired/`，可用 `-Optimized 目录` 指定待测副本。只读打开并另存重开，检查业务区、保留区和区域外录入格式。清理处单列 |

效果和耗时报告只统计真实工作簿。合成输入用于验证格式边界、大小兜底和资源限制。按轮汇总真实样本的耗时，取各轮总耗时的中位数。计时包含进程启动、诊断、写入和同步，输出校验和 Excel 打开时间另计。

副本内容检查和刷新前运行 `py -m pip install -r requirements-dev.txt`。刷新时如发现 `target/repaired-previous`，先核对上次发布的备份。清理构建目录前应确认没有刷新任务或待恢复的备份。日常 CI 不运行 Excel，不发布副本。更多验证方法见[引擎架构](../docs/architecture.md#开发验证)。

## 引擎基准与文档同步

在 Windows 上安装 `requirements-dev.txt` 中的依赖，备齐可信的 `sample/`，避免同时运行其他基准。更新实测文档还需要 PowerShell 7 和桌面版 Excel。日常检查文档无需这些依赖。

| 场景 | 命令 |
|---|---|
| 检查生成区、源码、清单及本地可用的原件 | `py -B tools/check_docs.py --strict` |
| 重新测量并检测回归，不更新基准，触发预警时返回非零 | `py -B tools/benchmark.py` |
| 复测、归档、更新基准与文档，性能预警只在终端和 CI 中显示 | `py -B tools/benchmark.py --update-docs` |
| 发现性能回归时保留上次基准和文档 | `py -B tools/benchmark.py --update-docs --fail-on-regression` |
| 仅修复生成区或调整模板后重新渲染，不重新计时 | `py -B tools/update_docs.py` |

当前数据只维护在 [latest.json](../docs/measurements/latest.json)。[README 摘要](../README.md)和[样本表](../docs/samples.md#最新引擎实测)由 `xlfix:benchmark` 标记界定，注明 CLI 与 Excel 的测量来源。请连同[归档](../docs/archive/measurements/benchmarks)一起提交。旧版 Excel 打开时间和规则对照实验单独[归档](../docs/archive/README.md)。

每轮使用同一份 release 程序。源码指纹覆盖锁文件、根包和 `crates/*` 各包的 `Cargo.toml`、存在时的 `build.rs` 和整个 `src/`，包含未提交的默认策略与评分。统一换行后按相对路径和内容计算 SHA-256。仅修改文档不会改变该指纹。

已测过相同文件的架构调整可选择 `py -B tools/benchmark.py --rounds 5 --update-docs --reuse-excel`。此模式重新测量 CLI 和引擎并执行独立校验，仅在样本集合、输入、输出和实际动作指纹逐一相同时沿用此前的 Excel 打开记录。报告保留原测量时间，并明确标注复用。新文件需要实测。

默认更新文档时，`verify.ps1` 为每个原件和临时副本分别启动独立 Excel 实例，禁用宏、事件和外链更新，只读打开一次。计时仅覆盖 `Workbooks.Open`。原件无法打开时记录失败，工作表数以副本为准。副本打开失败、进入修复模式、文件指纹不符或记录不完整时保留原文档。

引擎默认测三轮，可用 `--rounds 5` 增加轮次。CLI 墙钟时间和引擎 `done` 时间分别比较。整批时间增长超过 10%，单件增长同时超过 20% 和 100 ms，或整批、单件输出增长超过 1% 时预警。按同一批原件的各轮总时间取中位数，单件按各轮独立取中位数。变更了原件集合或指纹时跳过整批和受影响文件的性能比较。

脚本在临时目录生成副本。重复执行的动作和输出必须一致，内容及外链校验失败时不会更新。即便独立校验通过，若输出指纹或实际动作变化，也会列出差异并停止。复核后在原命令后追加 `--accept-changes` 和本次输出的 ID。该 ID 绑定上次记录、源码、输入、输出及动作，不受计时波动影响。核对时可用 `bench_compression.py --keep 新目录` 保留副本。仅在有意更换原件时追加 `--changed-inputs`，先确认对应样本校验仍适用，复测后运行 `py -B tools/refresh.py` 同步本地副本和发布清单。

GitHub Actions 无需私有样本，检查源码指纹、清单中的输入指纹、上次归档及重新渲染的文档。已写入基准的性能或体积预警也会在 Actions 中标注。有本地样本时也比较实际 SHA-256。`refresh.py` 发布前使用待发布清单核对输入和输出，发生差异时保留已发布副本。

## 跨平台回归

- `py -B tools/check_baseline.py` 使用私有冻结包重放 CLI，检查帮助、完整诊断、两档计划、直接执行、`apply` 及 [v0.2 客户端](../docs/client-v02.md)重放的动作与字节。使用临时输出，保留已发布副本。
- [离线构建和浏览器测试](experiments/wasm/README.md)覆盖共享 SDK、Worker 和下载。公开 CI 使用合成工作簿，完整回归使用私有 v0.1 样本。

## 对照 Excel 重新保存的结果

先用 `xlfix optimize INPUT OUTPUT` 生成有动作的待测 XLSX，放入单独目录。以下命令使用本机 Excel 对可信副本只读打开，禁用宏、事件和外链更新，连续另存到新目录。请保留原始输入和输出目录，避免同名文件互相覆盖。

```powershell
./tools/experiments/excel_compression.ps1 -Source .local/engine -Destination .local/excel
py -B tools/experiments/check_excel_compression.py .local/engine .local/excel
py -B tools/experiments/repack_excel.py .local/excel/1
```

第一个 Python 脚本按部件名对齐，逐字节检查解压内容，再比较相同内容的压缩方式和原始压缩数据。内容改写、增删和无可比部件的文件单独记录。压缩不匹配或某轮完全无可比部件时返回非零。加 `--exact-file` 还要求包括元数据在内的整个文件逐字节一致。

第二个脚本分别以 Excel 原包和去掉压缩的 ZIP 为输入，执行 `repair --goals recovery`。选用没有待修复动作的输入，检查两种空计划均不写包、不回退，且输出各自与输入逐字节一致。

## 优化规则评分

`py -B tools/experiments/score_rules.py` 读取[归档计时](../docs/archive/measurements/rule-scores/timings.csv)，用[空白样式新计时](../docs/archive/measurements/blank-edges/timings.csv)替换两条旧规则的对照，按文件计算时间和体积收益，依次输出[排名、单项分明细](../docs/rules.md#优化收益排名)和[样本对照](../docs/archive/reports/sample-experiments.md#单条优化规则对照)的 Markdown 表格行。只需 Python 标准库，无需重跑 Excel。

默认按版本取三轮耗时中位数，打开性能占 70%，体积占 30%。`--open-weight` 接受 0 到 1 的打开权重，剩余权重分给体积。`--round` 可单独选一轮检查计时波动。两种选项都保留[固定参照值](../docs/rules.md#计算方法)。

```powershell
py -B tools/experiments/score_rules.py --open-weight 0.9
py -B tools/experiments/score_rules.py --round 2
```

更新归档或默认权重后，运行 `py -B tools/experiments/score_rules.py --write-scores` 生成[编译用分数](../crates/xlfix-core/src/rule_scores.rs)，同步更新输出表格和规则说明，然后重新构建。Rust 用未取整总分判断，只有大于 50 分的优化规则才默认启用。CI 校验分数文件与归档计算结果一致。临时试算不会写入引擎。

在装有 Excel 的 Windows 上重新测量时，使用可信的本地样本和新的实验目录。脚本只在该目录写计划、临时副本和记录，保留 `repaired/`。为减少干扰，测量时避免同时跑其他基准。

```powershell
cargo build --release --locked
./tools/experiments/score_rules.ps1 -Root .local/runs/rule-scores
# 仅重测 blank-styles 时用独立目录
./tools/experiments/score_rules.ps1 -BlanksOnly -Root .local/runs/blank-scores
py -B tools/experiments/score_rules.py .local/runs/rule-scores/timings.csv
# 用完整旧版副本目录与当前 repaired 对比。计时和格式检查各用新目录
./tools/experiments/score_rules.ps1 -Previous .local/old -Current repaired -Root .local/runs/compare
./tools/experiments/blank_styles.ps1 -Previous .local/old -Root .local/runs/verify15 -Samples 15 -Roundtrip
./tools/experiments/blank_styles.ps1 -Previous .local/old -Root .local/runs/verifywide -Samples 8,14
```

为避免启用方式变化影响评分对照，`default` 固定沿用 2026-12-18 的实验基线，修复之外只启用 `compact-links` 和 `dead-names`。`no-规则名` 表示从基线移除该规则，直接用规则名的组向基线加入该规则。更新分数前核对各组计划只相差一条规则，检查变慢的样本、非空计数和适用范围。当目标工作表或操作改变时，同步调整运行测试。

## 实验工作目录

[WebAssembly 离线原型](experiments/wasm/README.md)在独立目录构建，浏览器回归需本机 v0.1 冻结包、Playwright 和 psutil。该实验不改变原生构建依赖。

一次性运行可用 `py tools/experiment.py workbook12.xls -- ./target/release/xlfix.exe plan sample/workbook12.xls optimize`。它只复制指定样本、工具及已有的 release 程序，并将子进程的实验目录指向临时工作区。命令退出后清理。

跨命令的实验默认保存在 `.local/runs/`，由 Git 忽略。可在一个新的 PowerShell 窗口为整轮实验设定 `$env:XLFIX_RUNS = ".local/runs/trial-01"`。支持 `--root` 或 `-Root` 的脚本接受具体阶段目录，显式路径优先。第 12 阶段从同一级的 `phase11/probes/` 读取上一阶段数据。运行前确保使用新的目录，避免覆盖记录或混用不同版本。

`target/` 只放构建产物和可丢弃的临时数据。长期对照程序、历史工作簿、参数及日志按批次归入 `.local/baselines/`。清理前核对 SHA-256，在独立空目录试恢复，并确认没有待恢复的发布备份。参见 [v0.1 归档记录](../docs/archive/reports/v0.1.md)。

`tools/experiments/` 主要用于复现研究，其中评分工具仍参与当前规则验证。[`examples/column_style.rs`](../examples/column_style.rs) 是旧版列样式原型，[大表测试](../crates/xlfix-core/src/xml/sheets/dense.rs)仍引用它。生产实现见 [blank-styles](../crates/xlfix-core/src/xml/blanks.rs)。

| 工具组 | 准备与复现 | 主要产物 |
|---|---|---|
| [phase09](experiments/phase09) | 样本 15，先运行 `py tools/experiments/phase09/phase9_prepare.py`，按[第 9 阶段](../docs/archive/reports/phase9-results.md)继续 | `phase9/probes/` 的布局对照、格式及打开测量 |
| [phase11](experiments/phase11) | 样本 13，按[第 11 阶段](../docs/archive/reports/phase11-results.md)依次运行 inventory、errors、prepare、shared、order 及 Excel 测量 | `phase11/` 的清单、PACK 与共享公式对照 |
| [phase12](experiments/phase12) | 保留上一步产物，按[第 12 阶段](../docs/archive/reports/phase12-results.md)运行 mini、scope、formulas、names 及 Excel 对照 | `phase12/` 的公式变体、值和耗时 |
| [names](experiments/names) | 新实验从[直接引用](../docs/research/direct-names.md)开始。早期[失效名称](../docs/research/dead-names.md)、[同名遮蔽](../docs/research/name-shadow.md)、[未使用名称](../docs/research/unused-names.md)使用各自的基线 | 计划、名称计数、差异清单和 Excel 对照范围 |

历史报告中的旧参数、源码和结果对应当时版本。当前参数见[迁移说明](../README.md#从旧版迁移)。引用旧版输入时请核对报告要求的指纹。通过 `audit_dead_names.py --root 目录` 指定包含 `before/` 的历史对照，通过 `check_name_shadows.py --baseline 目录` 指定包含 `ranges.csv` 和 `after/` 的单字符实验。两组 Excel 脚本共享 [NameCheck.cs](experiments/names/NameCheck.cs)。实验专用 [unused_zip.rs](experiments/names/unused_zip.rs) 的隔离构建步骤见[研究记录](../docs/research/unused-names.md)。

保留重要基线时，把输入指纹、引擎版本、参数、计划、测量和必要工作簿一起备份。确认可恢复后再清理本轮目录。旧版工作簿、业务名称及加载项配置留在本地。实验副本可能丢失配置或公式，不能用于替代业务文件。
