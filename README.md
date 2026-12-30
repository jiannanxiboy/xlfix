# xlfix

> 公开版不含原始工作簿。基准报告中代表工作簿、部件及动作的指纹已替换为匿名编号，仅用于比较记录是否相同。源码和程序校验值仍可用于验证构建。[了解样本与复测限制](docs/samples.md#公开数据说明)

[打开网页版](https://www.wangzhihao.site/projects/xlfix/) · [构建离线版](clients/web/README.md) · [MIT 许可证](LICENSE)

Rust 离线工作簿修复库与命令行工具，支持本仓库样本中已验证的 XLSX（OOXML）和 XLS（OLE/BIFF8）故障。引擎只读原件，输出到同格式的新文件，拒绝覆盖已有文件。运行时无需 Excel、Python 或网络。

[全部规则与风险](docs/rules.md) · [优化收益排名](docs/rules.md#优化收益排名) · [15 份样本与修复效果](docs/samples.md) · [架构与库接口](docs/architecture.md) · [研发档案](docs/archive/README.md) · [v0.1 基线](docs/archive/reports/v0.1.md) · [客户端开发计划](TODO.md)

**客户端协议**　[v0.2 接口与兼容性](docs/client-v02.md)提供独立的 `xlfix client` 命令和浏览器会话。新入口核实格式、限制解压量，并在执行前核对有损动作的确认 ID。下方原有命令保持 v0.1 行为，供可信输入使用。

**开发入口**　[Cargo Workspace](docs/architecture.md#cargo-workspace) 共用同一份引擎，保留根包 `xlfix` 和原 CLI。[TypeScript SDK](packages/sdk/README.md) 提供规则目录、分析会话、计划预览、执行和取消。

**Excel 客户端**　[Windows x64 安装与使用](clients/excel/README.md)。**bg → 打开 bg** 启动独立窗口。原生首屏可立即选择文件，WebView2 按需加载与网页版[共用的 Vue 界面](docs/excel-ui.md)。桌面直接调用 Rust 引擎，使用系统文件框另存副本。COM 接口保留已保存版本和编辑快照。[0.3.0 与 0.2.1 的启动和内存实测](clients/startup-lab/results-v030/README.md)。

**Web 客户端**　[构建、部署与离线验证](clients/web/README.md)。将 `dist/xlfix-web.html` 单独复制到本机直接打开，或作为静态页面部署。Vue 界面通过 SDK 在浏览器 Worker 内运行同一 Rust 引擎。在文件名旁切换到[性能诊断](docs/research/performance-web.md)，查看按风险排列的项目、工作表和引用范围。XLSX 文件可点「查看占用」，按工作表或内容类型查看文档体积。点击扳手可跳到「处理方案」中的对应行。处理方案按规则汇总，默认勾选继承引擎的 `optional` 设置，可在明细对话框中搜索、排除对象。悬停在警告图标上可查看影响，点击“生成副本”即确认执行当前勾选的操作。诊断或生成用时过长时，可在进度条下查看和复制[处理日志](docs/task-logs.md)。工作簿和日志均不会自动上传。原[离线实验页](tools/experiments/wasm/README.md)保留用于对照。

<!-- xlfix:benchmark:start -->
[最新引擎实测](docs/samples.md#最新引擎实测) · 默认 `optimize` 处理 15 份样本，体积从 464.05 MiB 变为 178.35 MiB（缩减 61.57%），引擎用时 3.889 秒，CLI 总耗时 3.997 秒。
<!-- xlfix:benchmark:end -->

## 快速使用

在仓库根目录用 PowerShell 7 运行。已有 release 程序时可略过构建。示例中的 `sample/` 工作簿未随仓库分发，请替换为自己的文件路径。处理业务文件建议从 `plan INPUT repair` 开始，先检查计划中各动作的对象、数量和影响。

```powershell
cargo build --release --locked
$exe = ".\target\release\xlfix.exe"
& $exe diagnose sample/workbook12.xls > report.json 2> scan.jsonl
& $exe plan sample/workbook12.xls repair > plan.json 2> planning.jsonl
& $exe apply sample/workbook12.xls plan.json fixed.xls 2> execution.jsonl

# 也可以一步完成诊断、计划和修复
& $exe repair sample/workbook9.xlsx fixed.xlsx 2> events.jsonl
```

`diagnose` 完整诊断，`plan` 生成计划，`apply` 重新核对输入和动作后执行。可从计划的 `actions` 中删除不想执行的条目，移除必要修复可能导致文件仍无法打开。空计划逐字节复制原件。JSON 结果走 stdout，进度和错误走 stderr，失败时返回非零退出码。

## 选择档位和目标

直接执行时用档位作命令。预览时用 `plan INPUT repair` 或 `plan INPUT optimize`。请先看[规则的触发条件与风险](docs/rules.md)，尤其是可能丢弃名称、外链和对象的 `rebuild-biff`。

| 命令 | 默认行为 | 可选规则 |
|---|---|---|
| `xlfix repair INPUT OUTPUT` | 修复影响打开的已知异常，补缺失的 Normal 样式 | — |
| `xlfix optimize INPUT OUTPUT` | 包含修复，另压缩行尾和列尾的重复空白格式、精简外链空表缓存 | [`normal-view`](docs/rules.md#normal-view)、[`dead-names`](docs/rules.md#dead-names)、[`unused-names`](docs/rules.md#unused-names) |

`repair` 规则不参与评分，在[规则总览](docs/rules.md#规则总览)中按命中样本数从多到少排在前面。**仅 `optimize` 规则按[综合分](docs/rules.md#优化收益排名)选择。** 未取整总分大于 50 分时默认启用，等于或低于 50 分时需显式选择。

`--goals` 按预期收益筛选动作。省略时选择全部目标，可用逗号组合 `recovery`（恢复打开）、`startup`（打开提速）、`style`（样式修复）、`runtime`（运行提速）、`size`（减小体积）。生成计划时始终保留打开修复。其余规则在档位内命中任一目标就入选一次。目标不保证实际收益。

**空白格式清理范围。** [`blank-styles`](docs/rules.md#blank-styles) 在内容区右侧或下方逐格比较样式。与实际继承样式一致的空白格，即使只有一个也可以无损省略。延伸至 XFD 列或第 1,048,576 行时，也可在保留例外格式的前提下调整行列默认值。只有丢弃不同的格式才要求未到物理边界且单方向连续超过 10,000 格，清理处恢复原默认样式。若需保留这些格式，先从计划中移除相应工作表的动作，再用 `apply` 执行。`--include` 可重复或用逗号分隔，重复指定已启用的优化规则不会重复执行。

**XLSX 名称清理只有两条优化规则。**

- [`dead-names`](docs/rules.md#dead-names) 通过 `--include dead-names` 或 `--dead-names default` 启用，不限定义总数。只删除必然报错、未发现引用且无同名冲突的多字符名称。要同时清理符合条件的单字符名称，使用 `--dead-names all`。
- [`unused-names`](docs/rules.md#unused-names) 仅通过 `--include unused-names` 启用，目标须包含 `startup`。从公式和 Excel 原生功能字段沿依赖链保留名称，删除其余定义，包括未使用的循环和隐藏配置。[样本实测](docs/research/direct-names.md)已确认会删除加载项配置。宏、动态目标、外部调用和手工导航也可能受影响。

```powershell
# 查看兼顾打开速度和体积的计划
& $exe plan sample/workbook8.xlsx optimize --goals startup,size
# 按默认策略优化，保留动态名称涉及的宽表格式
& $exe optimize sample/workbook8.xlsx optimized8.xlsx
# 预览保留样式和清理样式的范围与数量
& $exe plan sample/workbook15.xlsx optimize --goals size
# 额外清理失效名称
& $exe optimize sample/workbook8.xlsx compact8.xlsx --goals size --include dead-names
& $exe plan sample/workbook15.xlsx optimize --include dead-names
# 预览未发现引用的名称清理，不启用失效名称清理
& $exe plan sample/workbook7.xlsx optimize --include unused-names
```

### 输出压缩

**XLSX 统一按 Excel 的方式压缩。** `repair`、`optimize` 和 `apply` 有动作时按 Excel 16.0 实测的 Deflate 参数和 ZIP 文件头离线写包。没有动作时直接复制原件，不重打包。XLS 继续使用 BIFF 写入逻辑。Excel 另存时仍可能改写内容、元数据或压缩流。

**纯优化保证输出不大于原件。** 封包后比较完整文件的实际字节数。若纯优化导致增大，则恢复原件的逐字节副本，报告 `size-fallback` 并清空生效动作。只要选中了修复动作，即使经 `optimize` 执行也会保留修复，必要时允许增大并报告 `repair-growth`。`plan` 列出候选动作，执行结果列出实际生效动作。见[样本体积与耗时](docs/samples.md)。

### 从旧版迁移

仅目标名称不同的旧计划可直接导入，执行结果会使用新名称。新建计划时请使用上面的目标值。

移除命令行中的 `--compression` 及其取值。Rust 接口已移除 `Compression`、`Policy.compression`、`Execution.retried` 和 `Execution.kept`。含 `policy.compression` 的旧计划须用 `xlfix plan` 重新生成，并复核手工筛选的动作。

`tail` 和 `column-style` 已合并为 `blank-styles`。旧规则 ID 不再接受，含旧动作的计划需要重新生成。可逐表移除 `blank-styles` 动作。

| 处理需求 | 对应命令（使用当前默认规则） |
|---|---|
| 仅恢复打开 | `xlfix repair INPUT OUTPUT --goals recovery` |
| 同时修复样式（原 `style`、`restore`） | `xlfix repair INPUT OUTPUT` |
| 优化打开或运行速度（原 `clean`、`runtime`、`reshape`） | `xlfix optimize INPUT OUTPUT` |

失效名称清理已取消 10,000 条门槛。原 `--include small-dead-names` 改用 `--include dead-names`，仍接受 `--dead-names small`。原 `--include single-char-names` 改用 `--dead-names single`，现在与 `--dead-names all` 一样，**小工作簿也会同时清理多字符和单字符名称**。这些参数都不会启用 `unused-names`。单独启用 `unused-names` 时，划给 `dead-names` 的多字符名称会保留。

含已移除选项或规则的旧计划须按新参数重新生成，复核手工删减的动作。库接口使用 `Scope::Repair` 和 `Scope::Optimize`，见[架构说明](docs/architecture.md)。

引擎只识别部分 XML 写法和 BIFF8 结构。诊断为空不能证明文件健康。引擎不做通用 XML 纠错、公式重算、解密或不可信文档的安全过滤。

## 查看最新修复结果

原件放在 `sample/`。日常检查直接打开 `repaired/` 中的同名文件，每份样本只保留一份输出，具体选项见[清单](docs/repaired.csv)。样本和副本仅保留在本地。手工修复或编辑请使用该目录以外的新路径。

用 `py -B tools/refresh.py --check` 只读核对原件、现有副本、清单和实测基准。需要发布副本时运行 `py -B tools/refresh.py`。脚本构建 release，通过内容和外链检查，核对源码、文档及待发布文件指纹后，替换上次输出并更新[清单](docs/repaired.csv)。若已有副本被手动修改或目录中有其他文件，脚本会停止。

## 开发验证

默认检查仅需 Rust、rustfmt、Clippy 和 Python 3.11 以上版本，无需本地样本、Excel 或第三方 Python 包。引擎变更后的[复测与文档更新](tools/README.md#引擎基准与文档同步)需要本地样本。

```powershell
py -B tools/ci.py
# 已备齐 sample/ 时追加 15 份本地样本回归
py -B tools/ci.py --samples
```

也可单独执行 `cargo test --locked` 或 `cargo test --release --locked --features sample-tests`。这两条命令均不会刷新 `repaired/`。

批量刷新和副本核对另需 `py -m pip install -r requirements-dev.txt`。用 `py tools/check.py` 和 `py tools/check_links.py` 检查已有副本。仅在需要发布新副本时运行 `py tools/refresh.py`。本机 Excel 验证、实验复现和清理方法见[工具指南](tools/README.md)。[规则表](docs/rules.md)说明当前行为，[研发档案](docs/archive/README.md)保留历史结论。
