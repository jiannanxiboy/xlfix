# xlfix 的 Excel 插件架构选型

2026-12-22 · 设计建议与局部实测 · [第六阶段产品需求](../../TODO.md) · [客户端协议](../client-v02.md) · [引擎架构](../architecture.md)

0.3.0 起的实现见[共用界面架构](../excel-ui.md)和[Windows x64 客户端](../../clients/excel/README.md)。0.2.0 版采用 Slint 软件渲染，在独立进程内用客户端专用文件适配层支持取消与发布。三种来源均已接通方案预览、风险确认和副本输出。下文保留选型时的设计与目标，UDF 仍为未来独立 XLL 扩展。

**首选 Windows 原生 Rust COM 加载项，文件处理放在按需启动的 Rust 桌面进程。将来的工作表函数单独走 Rust XLL。** 假设首发为 Windows x64 上的 64 位桌面 Excel，企业允许部署本地签名组件。这里的“性能”优先看 Excel 每次启动的增量、主线程最长停顿、点击到首份计划和交付副本的时间。公式重算吞吐量单独验收。

目前有引擎会话和 Excel 快照测量，尚无加载项之间的对比实测。若只比较微小文件的单次完成时间，进程内后台线程可能占优。选择独立进程主要为了控制 Excel 的内存占用与故障影响，并让同一个界面在 Excel 之外也能修复打不开的文件。

## 一次用户操作经过哪些组件

```text
EXCEL.EXE
  xlfix_excel.dll       Rust cdylib，Office STA，Ribbon、来源选择、必要时 SaveCopyAs
        │               单次启动消息，传工作标识、来源类型、本机路径或快照标识
        ▼
  xlfix_desktop.exe     按需启动，独立 Win32 消息循环，选文件、计划、确认、进度、结果
        └─ 工作线程     xlfix_native::open_client → Session<Native> → xlfix-core
                            只读输入 → 写前复核 → 同目录暂存并同步 → 新副本

EXCEL.EXE（有公式需求后才安装）
  xlfix_functions.xll   Excel C API → 无 Office 依赖的 Rust 计算函数
```

1. **修复外部文件**。即使没有活动工作簿也能点击。由桌面进程选文件、直接走 v0.2 预检，不调用 `Workbooks.Open`。现有 [15 份样本](../samples.md#最新引擎实测)有 8 份原件无法正常打开。修复成功后由用户决定是否打开副本。
2. **处理已保存版本**。对有本地路径的工作簿明确显示“磁盘上次保存的版本”。在点击时绑定工作簿及窗口，传给桌面进程只读打开。无需遍历单元格，也无需让 Excel 重写文件。存在未保存编辑时优先提供当前快照，须主动选择才处理旧版。[`Saved`](https://learn.microsoft.com/en-us/office/vba/api/excel.workbook.saved) 可写，仅作提示，不能证明内存与磁盘相同。
3. **处理当前编辑版本**。用户明确选择后，在 Excel 主线程对已绑定的工作簿调用一次 [`SaveCopyAs`](https://learn.microsoft.com/en-us/office/vba/api/excel.workbook.savecopyas)，把同格式快照写到私有本机临时位置。显示快照时间，后续编辑不进入本次任务。切换窗口不重定向任务。刷新快照时废弃旧会话、计划和确认。禁止调用原件的 `Save`、`SaveAs`，禁止写 `Saved` 或全局关闭事件、提示、计算。快照期间可能同步等待，提前提示，不承诺可中断 Excel 的保存。
4. **预览与交付**。桌面进程内部用 Rust 类型和有界通道。后台线程独占会话，界面只接收显示数据。目标改变时重新预览，有损动作默认不勾选，执行时仅传明确确认的精确 ID 集合。基于 `Outcome.applied`、状态与独立标志报告实际效果。快照模式的输入大小、回退与指纹均以快照为准，不能归因于磁盘原件。

### 输入边界

- 先看能力和实际格式。当前只接受可信 XLSX、BIFF8 XLS。对宏、签名、加密、XLSB 等已知不支持情形，在导出前尽量识别并拒绝，快照仍须走完整预检。禁止通过改扩展名或删掉保护信息继续。受保护视图、格式不明、策略禁止导出时停止当前操作，保留独立选文件入口。
- 新建未落盘文件只能走经过验证的快照路径。只读不代表无法导出，文件锁、云 URL、同步冲突、空间不足要分别提示，不能悄悄换来源。快照与副本所在目录不同会影响相对外链的解析，需对照引用目标并验证移动后重开，无法保证时提示或限制输出位置。
- `open_client` 持有已打开的输入句柄。写前复核能检测该输入字节变化，路径被替换时原句柄可能仍指向旧文件。磁盘模式还需核对文件身份及并发写入，无法稳定读取时提示重试或使用独立快照。绝不跨输入复用计划。

## 性能依据

### Excel 生成当前工作簿快照

本机 Windows x64，Excel 16.0.20625 x64。独立隐藏实例禁宏、禁事件、不更新外链，只读打开原件一次，连续三次输出到新的本地路径。只计 PowerShell 通过 COM 调用 `SaveCopyAs` 到返回的墙钟时间。真实插件内的调度、其他加载项和用户可见的卡顿需另测。

| 样本 | 原件 | 三次保存耗时 ms | 中位数 ms | 快照与原件逐字节相同 |
|---|---:|---|---:|---|
| 10 | 16.09 MiB | 459.10 / 452.56 / 400.06 | 452.56 | 0 / 3 |
| 15 | 55.53 MiB | 9318.33 / 9080.05 / 9142.69 | 9142.69 | 0 / 3 |
| 8 | 121.07 MiB | 17819.72 / 17572.10 / 17789.57 | 17789.57 | 0 / 3 |

9 次原件 `Saved` 均为真，快照后路径、只读、保存状态保持，快照通过 v0.2 预检。每份快照的默认优化规则与计数序列和对应原件一致，不能推出内容等价。由于指纹参与动作 ID，计划和确认必须针对实际处理的字节生成。一次快照在后续多次预览和执行间复用。若对每次选项切换都重新导出，样本 8 仅此项就要多等约 18 秒。

补测了三个临时合成簿，分别为未落盘的新簿、已保存的 XLSX 和 BIFF8 XLS。改动 A1 后调用 `SaveCopyAs`，重开快照均保留改动，原窗口仍然处于未保存状态。后两者原件哈希不变，编辑时 v0.2 能只读分析磁盘版本。该结果只覆盖本机默认格式和普通单元格编辑，不代表自动保存、共同编辑或第三方事件处理器下的行为。

### 复用分析会话

同一个 release 进程，15 份原件，3 轮交替顺序。两组均完整分析、`inspect`、一次按体积目标的 `preview`、移除需确认项、`execute` 到临时新文件。对照组仅在执行前额外释放并重新打开会话一次。每对都比对序列化后的实际结果与输出 BLAKE3，45 对全部一致。计时排除进程启动、Excel、UI、IPC 和输出对比。下表是每轮逐文件耗时之和。

| 路径 | 第 1 轮 s | 第 2 轮 s | 第 3 轮 s | 中位数 s |
|---|---:|---:|---:|---:|
| 执行前重开一次 | 35.113 | 34.646 | 34.700 | 34.700 |
| 保留同一会话 | 18.299 | 18.254 | 18.237 | 18.254 |

省下 **47.4%**。复用组 `open_client + inspect` 整批中位数 16.623 秒，单次 `preview` 的 45 次观测中位数 5 微秒、最大 22 微秒。这里仅测计划生成，渲染和消息排队另计。现有 [CLI](../../crates/xlfix-cli/src/client.rs) 的 `inspect`、`plan`、`execute` 分别打开输入。产品直接链接 [xlfix-native](../../crates/xlfix-native/src/lib.rs)，将会话生命周期绑定到一次任务即可避开重复扫描。

| 样本 | 复用组首次分析及检查 ms | 复用组含执行 ms | 重开组含执行 ms |
|---|---:|---:|---:|
| 8 | 2357 | 2567 | 4810 |
| 10 | 411 | 444 | 870 |
| 13 | 6602 | 6729 | 13324 |
| 15 | 1528 | 1721 | 3287 |

各格为三轮单件中位数，输入均为磁盘原件。快照计时来自另一项实验，不可直接相加声称为插件端到端耗时。仓库首页的 3.736 秒是兼容入口的默认优化，扫描范围、格式预检、选择策略不同。

### 下一项性能实验

样本 13 的首次分析值得优先处理。另测三次 `xlfix client inspect`，用外部计时器记录 stderr 各阶段首次事件，`analyze` 到 `ready` 中位数约 6.10 秒。再用兼容命令 `xlfix plan sample/workbook13.xlsx optimize` 隔离可选项开销。默认、追加 `--include dead-names`、追加 `--include unused-names` 三组各跑三次，墙钟中位数分别为 472、479、6161 ms，均为零动作。最后一组多出的时间提示应优先分析引用扫描。兼容命令只用于定位，不能据此直接预测新入口的耗时。

[当前会话](../../crates/xlfix-core/src/client.rs)在 [完整预检](../../crates/xlfix-core/src/client/guard.rs) 后固定使用 [`Scan::complete(true)`](../../crates/xlfix-core/src/selection.rs)。先保持 v0.2 行为。若首份计划仍慢，再试验显式声明扫描范围的新能力，先算默认候选，点击深入检查时补扫名称依赖并重新生成计划。界面严格区分“未扫描”和“零命中”。缺失候选时拒绝执行相关动作，不得用兼容接口绕过完整性检查、有损确认或写前复核。与完整分析对照结果和输出，验证扩展后才承诺提速。

### 复测方法

仓库根目录，可信本机样本，PowerShell 7。先通过原件指纹检查，再分开运行两组实验。Rust 例子仅依赖已有开发依赖。Excel 脚本使用独立 COM 实例，不注册加载项。临时工作簿在正常退出时删除。三种编辑状态的合成补测可按上文手工复现，脚本仅测只读原件。

```powershell
py -B tools/check_docs.py --strict --samples
if ($LASTEXITCODE) { throw '样本与基准不一致' }
cargo build --release --locked -p xlfix --bin xlfix --example client_session
if ($LASTEXITCODE) { throw '构建失败' }
./target/release/examples/client_session.exe 3
if ($LASTEXITCODE) { throw '会话对照失败' }
./tools/experiments/excel_snapshot.ps1 -Rounds 3 | ConvertTo-Csv -NoTypeInformation
```

[会话实验](../../examples/client_session.rs)输出微秒，按 `round` 与 `reopen` 分组汇总 `total_us`，再取轮次中位数。[快照实验](../../tools/experiments/excel_snapshot.ps1)输出毫秒，按样本取中位数。保留本机原始记录即可，不提交文档内容或路径。

## 自研框架的范围

| 候选 | 对 xlfix 的价值 | 取舍 |
|---|---|---|
| Rust COM DLL + Rust 桌面进程 | Excel 只承担入口和必要快照，解析故障不直接破坏 Excel 地址空间，独立分配内存 | 首选。需测冷启动、企业策略和快照交接 |
| Rust COM DLL + 进程内后台线程 | 少一次进程启动，同一引擎可直接调用，适合作为小文件性能对照 | 需处理 Excel 内存峰值、解析崩溃、线程退出与 DLL 卸载竞争 |
| 全部放进 XLL | [C API](https://learn.microsoft.com/en-us/office/client-developer/excel/programming-with-the-c-api-in-excel)适合高频工作表计算 | 当前主流程是文件修复，仍需处理 Ribbon、工作簿和交互。XLL 按公式需求引入 |
| [VSTO](https://learn.microsoft.com/en-us/visualstudio/vsto/architecture-of-vsto-add-ins?view=visualstudio) 或 [Excel-DNA](https://excel-dna.net/docs/introduction/) | 有现成的 Office 集成或 XLL 设施，适合做开发成本和性能对照 | 多一套 .NET 工具链和 Rust 互操作维护。Excel-DNA 也有 Native AOT 路径，不能单凭语言推断排名 |
| [Office.js](https://learn.microsoft.com/en-us/office/dev/add-ins/overview/office-add-ins) + WASM | 跨平台，能复用浏览器 SDK | 需处理网页托管、离线启动与宿主文件传递。当前引擎能力声明的输入上限为 WASM 128 MiB、原生 1 GiB。这是项目限制。若 Mac 或网页版成为硬需求，另行评估 |

**Rust 边界**。新增的加载项、桌面交互和未来 XLL 可以都用 Rust。底层采用微软 [windows-rs](https://learn.microsoft.com/en-us/windows/dev-environment/rust/rust-for-windows) 访问 Win32 和 COM。现有 [核心依赖](../../crates/xlfix-core/Cargo.toml)通过 `libz-sys` 静态链接 C zlib，以保持压缩与[冻结输出](../client-v02.md#本轮验收结果)一致。“纯 Rust”限定为新增客户端代码。全依赖去 C 是另一项需要字节、速度和回退回归的工作。

### Excel 宿主

- 用 `cdylib`、`DllGetClassObject`、`IClassFactory`、`DllCanUnloadNow` 实现最小进程内服务器。按 [Office Ribbon 约定](https://learn.microsoft.com/en-us/office/vba/library-reference/concepts/overview-of-the-office-fluent-ribbon) 实现 `IDTExtensibility2`、`IRibbonExtensibility::GetCustomUI` 和 Ribbon 回调的 `IDispatch`。内嵌静态 Ribbon XML。连接时只保留必要引用，按按钮 ID 分发，点击前不启动桌面进程、不扫文件、不启动常驻线程。[DllMain](https://learn.microsoft.com/en-us/windows/win32/dlls/dynamic-link-library-best-practices) 内不做复杂初始化。
- 把 Office 类型库里的少数接口固化为经过核对的绑定。只封装读取当前窗口、工作簿身份、路径、格式、保存状态、导出快照等必要调用。低频对象模型调用用小型类型化 `IDispatch` 包装，避免生成全套 Excel 对象模型。新功能若需要读取区域，优先批量 `Value2`，当前修复链路无需读取单元格。
- 遵守 [Office 线程模型](https://learn.microsoft.com/en-us/visualstudio/vsto/threading-support-in-office?view=vs-2022)。用不可跨线程的 Rust 类型约束 COM 引用，所有 Excel 对象访问与释放留在创建它们的 STA。对重入做显式状态检查，不持锁调用 Office。捕获可展开的 panic，映射为 HRESULT，不让异常穿过 ABI。对象、类工厂锁、回调和异步代码的生命周期都要纳入卸载判断。退出时幂等断开事件和引用，不等待后台任务或回调已关闭的窗口。

### 桌面交互与任务

- 首版用 Rust 调 Win32 通用控件，独立非模态窗口，原生文件对话框和虚拟列表。交互包括诊断摘要、规则影响、动作复选、确认、执行、另存与结果。首次点击再创建。避免在 Excel 内嵌浏览器。若将来确需停靠式窗格，再评估 [`ICustomTaskPaneConsumer` 和 `ICTPFactory::CreateCTP`](https://learn.microsoft.com/en-us/office/vba/api/office.ictpfactory.createctp) 要求的 ActiveX 宿主、每窗口实例和策略兼容性。
- 首版一个任务一个桌面进程，内部一个任务线程管一个会话。复用引擎现有并行度，限制重复点击，不给每张表再套线程池。按需启动的桌面进程本身就提供故障隔离，无需另建常驻服务。首版可用仅继承指定句柄的单向匿名管道传一次有长度限制的启动消息，含协议版本、任务 ID、来源和快照归属。走固定安装路径，不经 shell，避免把文件名或计划写入命令行、日志、网络。无需跨进程传整本文件或逐动作回调 COM。
- 快照目录限本用户访问，随机任务标识、限定目录和文件名。明确交接点，启动失败由创建方清理，接收后由桌面进程清理。对崩溃遗留物仅回收可核实归属且已失效的任务。Excel 退出后，已接收的任务可以独立完成，仍须用户选择目的地并确认风险。界面中的文件名和来源时间固定。
- 保留 v0.2 的能力查询、格式边界、进度节流和错误恢复。普通进度可合并，状态变化和完成事件不能丢。提交前校验失败通常可修订后重试。[执行内部](../../crates/xlfix-core/src/client.rs)取走分析对象后失败须重开会话，不能盲目重试同一对象。
- **取消是上线前缺口**。原生能力当前是 `cancellation = "none"`。给预检、哈希、扫描、写出及并行任务增加共享取消信号，在块边界退出，回收线程和暂存。同步操作返回后、[发布](../../crates/xlfix-native/src/lib.rs)前以一次原子状态转换裁决取消与提交。取消先赢则丢弃暂存。提交先赢则显示“正在完成”，以 `persist_noclobber` 实际结果为准。保留同目录同步、拒绝覆盖和体积回退。进度回调不能代替取消，强杀进程也无法保证回滚。异常断联时先核实目的地，禁止自动覆盖或声称取消成功。

## UDF 扩展

[Excel 多线程重算规则](https://learn.microsoft.com/en-us/office/client-developer/excel/multithreaded-recalculation-in-excel)把 COM 加载项函数放在主线程。未来高频公式应由单独的原生 XLL 在 Excel 进程内计算，避免每个单元格调用 COM、另启进程或序列化 JSON。首版只预留依赖方向，等有明确公式和数据规模后再建 XLL。

- 在 [`xlAutoOpen`](https://learn.microsoft.com/en-us/office/client-developer/excel/xlautoopen) 中通过 `Excel12v` 和 [`xlfRegister`](https://learn.microsoft.com/en-us/office/client-developer/excel/xlfregister-form-1) 注册带产品前缀的函数。标量走匹配的简单类型，区域用 `XLOPER12` 数组等批量参数，定义空值、错误、字符串、溢出与动态数组语义。为关闭、重复加载和卸载做配对清理。
- 只给验证过的线程安全函数添加 `$` 注册标记。允许 Excel 调度并行，UDF 默认不开嵌套线程池。不访问 Excel 对象模型、弹窗、文件修复或发布流程。计算内核只依赖传入的数据，可与其他端共享。函数之间不共享可变返回缓冲区，按[内存所有权](https://learn.microsoft.com/en-us/office/client-developer/excel/memory-management-in-excel)为 DLL 分配的结果配套 `xlbitDLLFree` 和 `xlAutoFree12`。只有出现独立的高延迟需求再评估 [`xlAsyncReturn`](https://learn.microsoft.com/en-us/office/client-developer/excel/asynchronous-user-defined-functions)。
- 以首次全量重算、仅改单元格后的依赖重算、10 万个独立标量和等量批量输入分别验收。固定同一算法和输出语义，对照单线程、多线程、可用的内置函数及成熟 XLL。记录每秒单元格数、峰值内存和结果正确性。

## 适合 AI 辅助开发的边界

把每次新增命令的变化限制在命令定义、展示逻辑和可重放测试。少量 `unsafe` 只放在 COM、Win32 和未来 XLL 的 ABI 模块。锁定接口定义，测试 GUID、方法顺序、回调名、参数类型、结构尺寸、字符串释放、错误映射及重复加载卸载。禁止在业务模块里直接构造 COM 指针或手写第二套规则表。

用单一命令清单校验 Ribbon XML 与分发函数。用模拟宿主重放“点击 A → 切换 B → 完成 A”“预览中刷新来源”“校验失败再确认”“取消与提交竞争”等序列。引擎沿用 [v0.2 协议测试](../../tests/client_protocol.rs) 和跨端回归。功能和风险来自能力声明，规则标识与本地化文案分离。若后续出现 Excel 之外的第二个原生宿主，再提取通用层。

## 实施顺序与否决条件

1. **先过部署和加载验证**。在干净的 Windows x64 + 桌面 Excel x64 原型机上验证最小 DLL、空白簿外部入口、私有管道和签名桌面程序。安装器负责 COM 类、ProgID、[Excel Addins 登记](https://learn.microsoft.com/en-us/office/dev/add-ins/develop/make-office-add-in-compatible-with-existing-com-add-in)和卸载。用离线签名包、版本目录、退出 Excel 后切换版本及回滚。[进程位数](https://learn.microsoft.com/en-us/windows/win32/winprog64/process-interoperability)由 Excel 决定，x86、ARM64 分别构建测试后才声明支持。XLL 另验[信任策略](https://support.microsoft.com/en-us/excel/excel-is-blocking-untrusted-xll-add-ins-by-default)。
2. **检查企业策略**。Defender [阻止 Office 创建子进程的 ASR 规则](https://learn.microsoft.com/en-us/defender-endpoint/attack-surface-reduction-rules-reference#block-all-office-applications-from-creating-child-processes)可能阻止桌面程序启动。若目标组织强制此策略且要求全部操作在 Excel 内发起，就改测进程内后台线程版，或由用户独立启动桌面工具。不要要求关闭安全策略。进程内版须先证明线程池和代码在安全卸载前已经退出或模块生命周期受控，尤其是现有原生哈希使用的静态线程池。
3. **再跑完整任务**。外部文件先行，随后加已保存版本与编辑快照。验证损坏原件、未保存改动、只读、文件锁、外链、重算、切换与关闭、空间不足、同名冲突、取消、崩溃后清理。以同一字节输入与 Web 对照动作、风险和实际结果。禁止把用户文档、路径或计划送出本机。
4. **用同一输入决定最终实现**。无插件、最小 COM、进程内后台线程、独立进程四组交替。发布优化构建，记录 Excel 版本、机器、磁盘和其他加载项。冷启动与热启动分开，启动及交互每组至少 30 次，报告中位与 P95。真实样本至少 5 轮，报告逐件及整批中位，另列峰值。先保证原件和输出正确，再比较下表。若独立进程超预算，先拆分进程创建、首帧、消息和引擎时间，再判断是否改用进程内方案。

| 指标 | 建议首轮目标，均待实测 |
|---|---|
| 相对无插件，启动到 Excel 可交互的增量 | 同条件配对差值 P95 ≤ 30 ms，未操作时无桌面进程、无文件扫描 |
| 外部文件命令 | 主线程回调 P95 ≤ 16 ms，点击到本地可操作窗口 P95 ≤ 250 ms，启动工作异步排队 |
| 预览 | 从选项目标变化到列表更新 P95 ≤ 50 ms，不重开输入 |
| 当前编辑快照 | 每任务最多一次，单列 `SaveCopyAs` 时间和 UI 最长停顿，不套用外部命令的 16 ms 目标 |
| 大文件处理 | 分开统计到首份计划、确认到可用副本、两进程 Private Bytes、取消到停止时间与残留临时文件。与相同输入和选项的 v0.2 单会话基线对照 |

这些目标用来筛选原型。通过自定预算仍不足以证明在所有 Excel 插件框架中最快。

## 0.2.0 本机验收记录

2026-12-23，Windows 11 x64，Excel 16.0.20625 x64。三个 Ribbon 入口、新建未保存工作簿、带中文与空格的 XLSX 与 XLS、主机退出后快照另存、断开重连与注册清理通过。合成测试覆盖只读、独占锁、重选清除确认、错误确认 ID、同名替换、取消与发布竞争。15 份本地样本逐份核对原件和输出，结果与既有修复副本一致。对样本 5 的 BIFF 重建和样本 6 的控件移除，回归测试显式确认了对应动作。

已启动的独立 Excel 实例内，连续调用外部文件入口 30 次，每次创建并关闭新进程。计时含 PowerShell 反射与跨进程 COM，每约 20 ms 轮询主窗口句柄，按整毫秒记录，P95 取排序第 29 项。

| 观测项 | 中位数 | P95 | 最大值 |
|---|---:|---:|---:|
| 回调返回 | 1 ms | 4 ms | 5 ms |
| 发现主窗口句柄 | 58 ms | 87 ms | 99 ms |

此记录仅代表本机本轮测试。未测 Excel 冷启动增量、完整首屏可交互时间或跨框架性能排名。
