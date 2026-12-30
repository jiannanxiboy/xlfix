# 引擎架构与库接口

[快速使用](../README.md#快速使用) · [规则总表](rules.md) · [样本现状](samples.md) · [性能实验](archive/README.md)

## 客户端协议

[v0.2 客户端协议](client-v02.md)在[核心会话](../crates/xlfix-core/src/client.rs)中统一能力、预检、规则与动作标识、风险确认、聚合进度和执行结果。[原生命令](../crates/xlfix-cli/src/client.rs)与 [WASM 入口](../crates/xlfix-wasm/src/api.rs)复用相同逻辑。下文原生路径 API 和旧 CLI 保留 v0.1 的输入约定与进度粒度。

[Web 客户端](../clients/web/README.md)使用 Vue、shadcn-vue 和 Tailwind CSS，通过 SDK 在专用 Worker 运行 WASM。页面与引擎作为单个 HTML 独立分发。参见[初期架构选型与原型实测](research/web-client.md)。

[Excel 插件架构选型](research/excel-client.md)记录候选设计、原生会话复用和 Excel 快照的实测结果。[Windows x64 客户端](../clients/excel/README.md)采用 Rust COM 加载项、原生 Win32 选文件首屏和按需加载的 WebView2。[两端共用 Vue 源码](excel-ui.md)，浏览器通过 SDK Worker 调用 WASM，Excel 窗口通过受限消息调用本机 Rust。Excel 线程仅访问工作簿和处理 Ribbon 回调。桌面进程用同一个 v0.2 会话完成预检、方案预览和执行。客户端的文件适配层验证 Windows 文件身份，在同步后、发布前仲裁取消请求，沿用原生引擎的同目录暂存与拒绝覆盖策略。

## Cargo Workspace

| 包 | 职责 |
|---|---|
| [xlfix-core](../crates/xlfix-core/src/lib.rs) | XLSX 和 BIFF8、规则目录、[扫描选择](../crates/xlfix-core/src/selection.rs)、计划及校验、写入、体积回退和实际结果 |
| [xlfix-native](../crates/xlfix-native/src/lib.rs) | 路径、文件句柄、并发额度、并行哈希、可落盘缓存、同步和原子发布 |
| [xlfix-cli](../crates/xlfix-cli/src/lib.rs) | 命令行参数、计划文件、JSON 输出、进度与计时 |
| [xlfix-wasm](../crates/xlfix-wasm/src/api.rs) | WASI 单线程会话、[浏览器句柄](../crates/xlfix-wasm/src/host.rs)、请求与响应 |
| [xlfix](../src/lib.rs) | 根包重导出原生 API，[二进制入口](../src/main.rs)调用 CLI 包 |

旧 Rust 工程仍可使用 `xlfix = { path = "仓库路径" }` 和原有的 `xlfix::prepare`、`Analysis::execute_with_report` 等接口。新原生调用方可直接依赖 `crates/xlfix-native`。原来的 `cargo run --`、`cargo build --release --locked` 和 `target/release/xlfix.exe` 继续有效。脚本单独构建 CLI 可加 `-p xlfix`。

[平台接口](../crates/xlfix-core/src/platform.rs)分开只读输入、临时读写和输出发布。核心依照平台提供的并发额度调度独立任务，按原顺序汇总。原生端允许多线程，WASM 端在单个 Worker 中顺序执行。浏览器对小文件保留压缩快照，超过 128 MiB 切换到分块读取和分块输出。执行前重读，临时文件由内存页代替，输出封口后才交付 Blob，没有文件系统同步事件。两端默认使用同一 zlib 配置。

[共享 SDK](../packages/sdk/README.md) 一次完整分析后可反复预览。核心按策略和可选项生成计划，执行时再次检查输入和动作。CLI 单次操作通过 `Selection::scan` 缩小扫描范围。旧计划重放按原策略和保留动作选择扫描项。详见[复测步骤](../tools/experiments/wasm/README.md#复测)。

## 从输入到发布

[命令行](../crates/xlfix-cli/src/lib.rs)和 Rust 调用方共用[库实现](../crates/xlfix-core/src/lib.rs)。运行引擎无需 Excel、Python 或网络。开发脚本负责批量生成、独立校验和实机测量。

1. **诊断**　只读打开文件，计算 BLAKE3，按文件头选择 XLSX 或 XLS 扫描器。原生端至少 8 MiB 的输入在计算指纹和写前复核时均可用 BLAKE3 的并行实现。私有 Rayon 线程池最多使用四个线程，单核或线程池创建失败时按顺序计算。`Analysis` 持有输入文件、可执行的修复信息和公开的 `report`。报告记录格式、指纹、统计量、默认命中项 `findings` 和可选候选 `optional`。
2. **生成计划**　[策略定义](../crates/xlfix-core/src/policy.rs)把执行范围 `Scope`、目标集合 `Goal` 和失效名称范围 `DeadNames` 组合为 `Policy`。传入 `report.plan(Scope::Optimize)` 选择全部目标。传入 `Policy::new(Scope::Optimize, [Goal::Size])` 则只保留 `recovery` 和 `size`。每个动作必须在范围内且命中至少一个目标。`plan_with` 的闭包额外筛选可选项。计划包含 `blake3`、`policy`、`actions`。动作包含规则、最低档位、预期目标、对象、数量和影响说明。导入计划时自动转换历史目标名。含已移除选项或规则的计划需[重新生成](../README.md#从旧版迁移)。
3. **校验**　CLI 的 `apply` 读取已有计划后重新诊断，`repair` 和 `optimize` 在同一进程内复用分析结果。`Analysis::execute` 拒绝超出诊断档位、缺少 `recovery` 目标、指纹不符、目标不匹配、重复或与候选不一致的动作。原生端输出扩展名须匹配输入格式，目标路径须未被占用。写入前再次计算输入指纹。
4. **写入与发布**　原生端在输出目录创建临时文件，空计划直接逐字节复制原件，跳过封包。完成封包并刷新缓冲后，比较临时文件与原件的实际字节数。若选中的动作全部属于优化，结果变大时清空临时文件并从头复制原件，核对长度后再同步。已选中的修复不会因大小被撤销。同步成功后才发布到新路径，避免覆盖已有文件。发布完成发送 `done`。引擎不打开 Excel。

## Excel 压缩

有生效动作的 XLSX 统一由 [Excel 风格写入器](../crates/xlfix-core/src/xml/writer/excel.rs)封包。编译时由 `libz-sys` 静态链接标准 zlib，运行时不启动 Office。以下参数通过同一份解压数据与 Excel 16.0 Build 20625 另存的原始压缩流逐字节比对得到。

- [压缩器](../crates/xlfix-core/src/xml/writer/excel/deflate.rs)使用 raw Deflate，`level=1`、`windowBits=-15`、`memLevel=7`、默认策略和 `deflateTune(4, 4, 258, 16)`。部件结束时调用一次 `Z_SYNC_FLUSH` 再 `Z_FINISH`，不因读入分块而额外刷新。普通部件压缩后超过 2 MiB 转入临时文件。
- [单文件内并行压缩](../crates/xlfix-core/src/xml/writer/excel/parallel.rs)只预先压缩未改动、符合现有重压条件的 XML。每个部件 64 KiB 至 96 MiB，每本至多 64 个、合计解压后不超过 128 MiB。至少两项且合计达到 2 MiB 才并行，最多四个工作线程，每项压缩后超过 256 KiB 就转入临时文件。线程无法启动时仍可顺序写包。只有调用线程发送进度并按原顺序写入结果。
- [ZIP 写入](../crates/xlfix-core/src/xml/writer/excel/archive.rs)先确定每个部件的 CRC、压缩及解压大小，再写本地文件头。按部件用途预留 OPC 扩展空间，使用 DOS 起始日期，按需写入 ZIP64 长度、偏移量和目录。保持原输入部件顺序。
- 未修改且带额外刷新标记的 Office 压缩流尽量直接复用。标记来自压缩数据特征，不能证明由哪个程序写出。`customUI` 的自定义资源沿用原始存储，关系文件参与重压。已压缩的常见位图按存储模式处理。
- Excel 可能改写 XML、更新缓存、增删部件、调整 ZIP 顺序或改变流的分块。仅凭解压数据不能恢复所有历史写入细节。见[实测与限制](archive/reports/sample-experiments.md#excel-另存与压缩一致性)。

## 选择诊断接口

| 调用 | 扫描范围 | 扩展名称扫描 | 为后续执行缓存压缩后的工作表 |
|---|---|---|---|
| `diagnose(path, callback)` | 完整 | 是 | 否 |
| `prepare(path, callback)` | 完整 | 是 | 是 |
| `diagnose_for(path, scope, callback)` | 截至指定档位 | 否 | 否 |
| `prepare_for(path, scope, callback)` | 截至指定档位 | 否 | 仅 optimize |

CLI 的默认计划及执行通过 `Selection::scan` 选择 `Scan::without_names`，仍验证工作簿 XML、统计名称、检查修复与外链、保护样式引用。省去可选名称清理所需的依赖图及候选分析，不提供对应候选与依赖统计。请求名称清理或重放包含名称动作的计划时，使用完整的相应分析。库的原有诊断接口保留原扫描范围。

默认扫描会在 `optimize` 档位检查 `blank-styles`。使用 `analyze_with(path, scope, cache_blanks, requested, callback)` 可按规则 ID 选择需要发现的可选名称和空白样式。CLI 的 `plan` 和直接执行根据默认规则、目标、`--include` 和 `--dead-names` 选择扫描范围，`apply` 按计划中的策略和动作重新扫描。

范围决定扫描上限，目标在生成计划时筛选，允许同一份诊断对比多个目标。只生成默认计划时可用 `diagnose_for`。如果准备立即执行，用 `prepare_for` 可减少重复读取。局部诊断后希望提高档位，需要重新诊断。局部接口也会发现符合条件的 `blank-styles` 和 `normal-view`，前者默认选中，后者可用 `plan_with` 选择。CLI 直接执行且 `blank-styles` 符合策略，或重放计划保留了 `blank-styles` 动作时，准备空白样式缓存。

下面的函数对 XLSX 使用默认优化规则，只选恢复打开和减小体积的动作。输出路径须为新的 `.xlsx` 文件。

```rust
use std::path::Path;
use xlfix::{prepare, Goal, Policy, Scope};

fn repair_columns(input: &Path, output: &Path) -> anyhow::Result<()> {
    let analysis = prepare(input, &|_| {})?;
    let policy = Policy::new(Scope::Optimize, [Goal::Size]);
    let plan = analysis.report.plan(policy);
    analysis.execute(&plan, output, &|_| {})
}
```

`analysis.execute_with_report(&plan, output, callback)` 返回 `Execution`，包含生效计划 `applied`、整本回退标记 `size_fallback` 以及 `input_bytes`、`output_bytes`。原 `execute` 接口仍返回 `Result<()>`。CLI 的执行结果保持计划 JSON 结构，`actions` 反映实际写入的动作，事件流单独报告整本回退和修复增大。

对于 XLS，可用 `report.plan_with(Scope::Optimize, |f| f.rule == "normal-view")` 选择全部视图候选，也可在闭包中按 `f.object` 限定工作表。默认动作需要在执行前从 `plan.actions` 中移除才能跳过。

## 扫描与写出

- **XLSX**　[工作簿扫描](../crates/xlfix-core/src/xml.rs)协调扫描步骤，[关系解析](../crates/xlfix-core/src/xml/relationships.rs)处理工作簿内部目标和查询绑定。[分块读取](../crates/xlfix-core/src/xml/blocks.rs)与[文本解码](../crates/xlfix-core/src/xml/text.rs)限制大部件的内存开销。[外链分析](../crates/xlfix-core/src/xml/links.rs)复用引用扫描，按部件生成补丁。[写包模块](../crates/xlfix-core/src/xml/writer.rs)只应用计划选中的修改。空白样式预演直接使用同一 Excel 压缩器，缓存结束时释放压缩器，只保留压缩数据、CRC 和长度。执行时仅在计划选中相应动作时复用该部件，无需解压后再压缩。ZIP64 由引擎自动选择。通过 ZIP 和内容校验不能保证 Excel 能打开同等规模的文件。

- **工作表修复**　[公式和打印设置](../crates/xlfix-core/src/xml/open.rs)逐表独立检查。空白样式分析和引用检查会在读取原始工作表时同步筛查。只有完整读完且未发现可疑片段才可免去单独扫描。命中时按 XML 路径和命名空间确认位置，按原始字节范围合并选中的公式、打印和控件修改。同表有打开修复时，暂缓该表的空白样式优化，其他表可继续优化。
- **单独筛查**　[工作表调度](../crates/xlfix-core/src/xml/open/scan.rs)按解压大小从大到小派发工作，最多四个工作线程共享原文件，各自读取不同部件。`repair` 同时在调用线程处理工作簿、样式、查询和外链。`optimize` 只给尚未排除的工作表派发任务。没有工作线程时在调用线程顺序检查。候选由调用线程重新解析，动作按原包顺序报告。
- **大表解压**　对至少 1 MiB 的未加密 Deflate 工作表用 256 KiB 的压缩输入缓冲，复用每个线程的 1 MiB 解压缓冲。确认无命中前要求读至部件末尾并核对长度和 CRC。正常的非零打印份数和以 `&quot;` 开头的字符串公式可直接排除。可疑片段仍由 XML 解析器处理。其他压缩方式和小表沿用 ZIP 读取器。
- **外链与样式**　外链表名扫描统计每条外链的表数和超长候选。单链达到 500 张表才需要为精简检查引用，与定义名称数量无关。[样式检查](../crates/xlfix-core/src/xml/styles.rs)根据实际集合长度和引用推导新增 Normal 的 XF 索引。

- **空白样式**　[二维扫描](../crates/xlfix-core/src/xml/blanks.rs)记录内容边界、每列最后一个与默认样式匹配的行号、达到丢弃阈值的纵向段、当前尾段及功能范围。短表也扫描。回放时用原始行计算连续长度，再按行、列、XF 0 的顺序逐格求继承样式。写出时复核改写后的默认值，防止行列调整令原来的匹配失效。[输入解析](../crates/xlfix-core/src/xml/blanks/input.rs)只保留当前行和有界头尾，常见空白标签整段匹配，其他单元格走 XML 事件解析。[引用检查](../crates/xlfix-core/src/xml/blanks/references.rs)核对名称、工作表、图表、数据透视表源与表格，限制可丢弃的位置。[写回](../crates/xlfix-core/src/xml/blanks/defaults.rs)先拆分受影响的列定义，再逐行输出例外与保留单元格。物理边界的样式保护优先于另一方向的丢弃，预演与执行复用同一逻辑。`prepare` 和 optimize 的 `prepare_for` 每本工作簿共享 24 MiB 缓存预算，按重写后、压缩前字节数计量。超预算时丢弃该表缓存，执行时仅对选中的表重读并核对写出统计。
- **大表扫描**　解压后至少 8 MiB 且最右列号小于 10,001 时，先在前八行寻找最右列的内容。如果找到，再沿行边界读取到声明的最后一行，确认该行存在内容并读完表尾。两轴均达到边界才可排除外围空白，其余情况回到完整扫描。多核环境[最多并行处理两张大表](../crates/xlfix-core/src/xml/blanks/parallel.rs)，[同一文件句柄](../crates/xlfix-core/src/xml/shared.rs)上的两个逻辑游标只在定位与读取时互斥。进度按部件交错，动作及写出缓存的分配顺序仍按原包顺序。
- **复用扫描结果**　[精简视图](../crates/xlfix-core/src/xml/blanks/projection.rs)只从完整验证的候选表中保留，整本累计保留预算 8 MiB，扫描中的两张表各自也可能临时构建视图。引用检查可复用已验证的视图，无论表是否超过 128 MiB。工作表修复始终使用原始 XML 的位置。短宽表只在列样式、保护、内容范围、相邻单元格及物理边界都允许整段丢弃时合并计数。无法证明时还原成逐格记录预演，如有还原格需要保留则回到原 XML。视图不直接写入副本。命中缓存时，进度可直接标记该部件完成。上述预算和 24 MiB 写出缓存均限制留存量，并非进程峰值内存上限。

- **重复行与行尾**　[重复段处理](../crates/xlfix-core/src/xml/blanks/repeated.rs)从完整解析过的空白行或行尾提取行号位置。逐个递增地址后比较全部字节，缺行、行号进位增加位数或内容变化均重新解析。长表重复空白行预演时按保护范围、内容边界、纵向段端点和末行分段。每段用原写出逻辑计算首个结果，并只在其余行判定相同时复用。缓存只在当前工作簿内使用。

- **XLS**　[BIFF 扫描](../crates/xlfix-core/src/biff.rs)检查 Workbook 流，定位共享字符串补丁和[窗口视图](../crates/xlfix-core/src/biff/views.rs)。严重损坏且符合特定记录组合时才走重建路径。该路径的内容损失见[规则表](rules.md)。

## 名称诊断

[名称索引](../crates/xlfix-core/src/xml/names.rs)记录声明的作用域和字节区间。[XML 事件处理](../crates/xlfix-core/src/xml/names/events.rs)保留跨块上下文，[公式分析](../crates/xlfix-core/src/xml/names/formula.rs)区分实际引用和文本。[动作选择](../crates/xlfix-core/src/xml/names/actions.rs)统一处理数量和重叠区间。

优化档的两种名称动作均为可选。用 `report.plan_with(policy, |f| f.rule == "dead-names")` 选择多字符失效名称，不限定义总数。`DeadNames::Default` 序列化时省略，单用 `report.plan(policy)` 不会启用规则。兼容模式 `DeadNames::Small` 显式启用相同范围。`Single` 和 `All` 都显式启用并增加单字符名称。每份计划最多生成一个 `dead-names` 动作。用 `report.plan_with(policy, |f| f.rule == "unused-names")` 选择未使用名称清理。

在 `Optimize` 档，`diagnose_for` 和 `prepare_for` 发现多字符候选就检查引用。若还要覆盖只有单字符候选的工作簿，用完整诊断或在 `analyze_with` 的 `requested` 中请求 `dead-names`。请求 `unused-names` 会额外建立名称依赖图。没有任何相关候选时，名称总数再多也不会触发引用扫描。CLI 默认计划仍跳过可选名称分析。

[名称扫描器](../crates/xlfix-core/src/xml/names.rs)用 quick-xml 按元素读取定义和引用。原始字节区间用于写回，保留项无需重新序列化。全局和各局部同名项共享索引，逐定义判定。内置名称按完整标识匹配，普通名称不根据拼写片段推测用途。查询绑定取自查询表的名称属性。`dead-names` 遇到未知调用表时保护所有可能匹配项。外链缓存精简使用独立的引用索引。

在 `diagnose` 输出中，`defined_names`、`ref_errors`、`ref_error_per_mille` 分别表示定义数、纯错误数和纯错误占比（千分数，向下取整）。以下指标均以 `dead_names_` 开头。

| 指标 | 含义 |
|---|---|
| `compound` | 含 `#REF!` 但不等于它的表达式，不计入纯错误 |
| `compound_proven` | [错误传播分析](../crates/xlfix-core/src/xml/names/compound.rs)能证明必然报错的复合表达式，尚未排除保留名称和引用 |
| `compound_removed` | 通过保护检查的多字符复合表达式，已包含在拟删除数中。单字符对应 `single_char_names_compound_removed` |
| `reserved`、`single`、`unsupported`、`special` | 完整匹配的内置标识、单字符、语法不支持、特殊属性或表序号越界。单字符统计与后两类筛选结果可能重叠 |
| `candidates`、`candidate_keys` | 通过上述筛选的定义数、忽略大小写后的拼写数 |
| `scanned` | 为 1 才执行包内引用分析。未扫描时不能推断没有引用 |
| `referenced`、`conflict`、`uncertain`、`dynamic` | 依次保留的引用命中、作用域冲突、重复或解析不确定、动态目标不明 |
| `text_only`、`no_match` | 仅文本命中、未命中，两项之和为拟删除数 |

同一动作内，复合表达式对其他候选的引用按定义的 XML 起点记录。只释放已失去全部调用方且可删除的定义所产生的引用，循环依赖、跨动作引用和单字符与多字符之间的引用保留。未删除的全局定义还会保护内容不同的同名局部定义及其依赖。

最后两行每项还有 `_keys`、`_hidden`、`_local` 后缀，分别表示不同拼写、隐藏项、局部项数量。拼写可跨多个原因，隐藏和局部分类也会重叠。单字符候选和判定结果使用 `single_char_names_` 前缀。多字符失效项、单字符失效项和未发现引用的名称各自保存原始字节区间。重放时按策略重新计算失效名称数量，只合并动作允许的区间并按原始位置排序。

[`unused-names` 扫描](../crates/xlfix-core/src/xml/names/unused.rs)按原始声明顺序建立依赖图。每个节点对应一条定义及其原始 XML 字节区间。第二遍扫描区分名称公式的出边和其他公式或功能字段的直接引用。解析包内绝对路径和相对路径中的 `.`、`..`，通过内部关系定位表格、查询、控件和图表的所属工作表。有上下文时局部项优先，归属不明时追踪所有可能匹配的同名定义。完整匹配的 Excel 原生字段也作为入口。使用显式栈遍历可达节点，保留有入口的循环，删除孤立循环。声明值不用于猜测用途。

下列指标仅在请求可选扫描时提供。计划按 `dead_names` 模式扣除重叠区间，写回按相同策略分配区间。移除某个计划动作不会将其区间重新分配给另一项。

| 指标 | 含义 |
|---|---|
| `unused_names_candidates` | 原始定义总数，含 Excel 原生字段 |
| `unused_names_scanned` | 有定义进入引用扫描时为 1 |
| `unused_names_blocked` | 无法完整解析引用或两遍声明数不一致时为 1，跳过本次可选删除 |
| `unused_names_dynamic` | 出现无法静态确定的动态目标时为 1，不阻止清理 |
| `unused_names_roots` | 直接入口定义数，含原生字段 |
| `unused_names_removed` | 无法从入口到达的拟删除定义数，包含与失效名称动作重叠的定义 |
| `unused_names_visible`、`unused_names_local` | 上述拟删除项中未隐藏数、局部数，可能重叠 |
| `unused_names_overlap_regular`、`unused_names_overlap_single` | 与多字符、单字符失效名称动作的交集大小。按所选范围从总量中扣除后得到可选动作计数 |

## 进度事件

回调接收 `Event`，包括 `stage`、`object`、`completed`、`total`、`unit` 和可选的 `wait_ms`。CLI 另加 `elapsed_ms`，每行一个 JSON 事件。每个阶段和对象独立计量，客户端可按时间合并更新。手工构造事件时需填写 `wait_ms`，解构时可用 `..` 忽略额外字段。

| 阶段 | 含义与单位 |
|---|---|
| `hash`、`recheck` | 初次指纹、写入前复核，按输入字节计 |
| `raw-copy`、`copy` | 分别按压缩字节、内容字节计 |
| `open-scan`、`open-xml` | 单独筛查工作表和复核 XML，按解压字节计 |
| `blank-scan`、`blank-refs` | 工作表布局分析和跨表引用保护，按解压字节计 |
| `blank-plan`、`blank-write` | 计算净收益、无缓存时写出，按解压字节计 |
| `compress` | 并行重压未改动的 XML 部件，按解压字节计，多个部件的事件可交错 |
| `reuse-blanks` | 复用已压缩的工作表，按部件计 |
| `references`、`link-cache` | 引用扫描按解压字节计，UTF-16LE 按转码前计。外链缓存按部件计 |
| `normal-view` | 按选中的工作表数计 |
| `size-fallback`、`repair-growth` | 整本回退，或因包含修复而保留较大结果 |
| `seal`、`sync`、`publish`、`done` | ZIP 封包、同步落盘、发布、完成 |

[同步逻辑](../crates/xlfix-native/src/sync.rs)在等待期间可多次发送 `sync 0/1`，附上本次同步已等待的 `wait_ms`。只有同步成功后才发送 `1/1` 并开始发布。见[实测事件流](archive/logs/phase8/sync.jsonl)。

## 开发验证

[样本表](samples.md)展示当前引擎的默认处理结果，以及原件和对应副本在 Excel 中的打开耗时。单规则评分来自独立实验。见[复测与回归检查](../tools/README.md#引擎基准与文档同步)。

新规则先确认内容、公式、引用、格式及后续输入行为符合声明，检查 Excel 能否正常打开。满足这些前提之后，分别比较 Excel 打开耗时、最终文件字节数、相关运行操作耗时，另记引擎耗时和峰值内存。[评分脚本](../tools/README.md#优化规则评分)从归档对照计算[未取整总分](../crates/xlfix-core/src/rule_scores.rs)，编译时由 `policy.rs` 将总分大于 50 的优化规则设为默认，其余为可选。执行时不读取测量文件，`apply` 只执行计划中保留的动作。不把重建时丢弃对象产生的体积下降计为优化收益。

优化效果和处理耗时统一用[清单](repaired.csv)中的真实原件测量。合成输入仅用于正确性和资源边界测试。测量单条规则时用同一原件生成计划，复制计划并从一份中删除该规则的全部动作，保持其他动作及压缩策略一致。分别 `apply` 到临时目录，交替测量多轮 Excel 打开耗时，比较中位数。测量压缩策略时保持动作相同，逐部件核对解压内容。规则可能共同改写同一部件，不能直接相加各自节省的字节数。

[清单](repaired.csv)记录上次发布的 `optimize` 副本。新发布的 `compression` 列按实际写入路径记录 `excel`、`biff` 或 `copy`，历史记录沿用当时的档位。`include` 列表示本批次显式选择的可选规则，`actions` 列记录各文件实际执行的规则。用原件和最终文件长度计算 `saved_bytes = sample_bytes - output_bytes` 和 `saved_pct = 100 × saved_bytes / sample_bytes`，负值表示增大。比较版本时应核对原件 SHA-256、档位、可选规则和压缩策略。

[日常命令](../README.md#开发验证)覆盖批量刷新、Rust 测试、Clippy 和本机 Excel 验证。默认测试只使用合成数据。启用 `sample-tests` 才运行依赖本地 `sample/` 的常规测试。大文件基准需显式运行。参见[工具指南](../tools/README.md)。[刷新脚本](../tools/refresh.py)用 [repaired.csv](repaired.csv) 的 SHA-256 核对已有副本，独立内容和外链检查通过后更新清单。计划使用的 BLAKE3 与清单使用的 SHA-256 用途不同。

`py tools/check.py` 和 `py tools/check_links.py` 默认检查 `repaired`，也接受指定目录。外链检查对比样本 8、11、14、15 的缓存条目、引用及外链关系。现有副本和新批次都须验证样本 15 的 1,090 条空缓存删除。`py -B tools/refresh.py --check` 另行核对发布清单、实际文件与当前实测基准。

批量刷新和自动化测试使用临时目录。实验命令也可用 `tools/experiment.py` 在一次性目录运行。列出需要的样本文件名，以 `--` 分隔待执行命令。脚本复制指定样本、开发工具和已有的 release 程序，运行结束即清理。下面的命令仅在终端展示计划及事件，不保留第二份工作簿。

```powershell
py tools/experiment.py workbook12.xls -- ./target/release/xlfix.exe optimize sample/workbook12.xls test.xls --include normal-view
```

复现历史多步骤实验时，将同一组命令放入一个 PowerShell 脚本，通过 `-- pwsh -NoProfile -File 脚本绝对路径` 一次运行。脚本用相对路径在临时目录共享中间文件。需要保留的测量数据应先导出到外部目录。直接调用历史阶段脚本默认写入 `.local/runs/`，可用 `XLFIX_RUNS` 指定独立目录。

开发侧大文件测试使用 64 位 Windows Python。先构建 release，再执行 `py tools/check_large.py`。附加 `--zip64` 会在 target 临时目录生成超过 4 GiB 的测试包，需至少 10 GiB 空闲空间。脚本只在临时副本中插入 XML 空白，对修复进程施加 128 MiB 的提交内存限制，并与原样本修复结果对照。该测试不启动 Excel。

`py tools/check_large.py --dense --zip64` 还会对新增的三份原件运行 optimize，并直接测试高密度工作表扫描，包括累计超过 4 GiB 的连续读取。强制扫描、内容摘要比对和内存限制仅用于开发验证。
