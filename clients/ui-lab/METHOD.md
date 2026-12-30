# xlfix 诊断窗口实验方法

## 边界

只替换独立桌面进程的 UI。在实验目录内生成四个 Windows x64 程序，每次构建只选一个后端。

| 构建 | 来源 |
| --- | --- |
| win32 | 直接引用 [现有 Win32 窗口](../excel/desktop/src/ui.rs) |
| femto | [Slint 界面](ui/window.slint) 和 [Rust 适配](src/sl.rs)，winit + FemtoVG |
| skia | 同一份 Slint 界面及适配，winit + Skia |
| gp | [GPUI Kit 界面](src/gp.rs)，包含组件与图标资产 |

[构建脚本](build.rs) 在 OUT_DIR 里复用 [桌面入口](../excel/desktop/src/main.rs) 的参数解析、工作线程、实际诊断、报告和错误处理，只替换模块声明。两个新界面共用 [状态与选择器](src/shell.rs)。当前做法用于隔离实验。入口结构变动时要复核提取逻辑，产品化时可将控制器抽成普通 Rust 库。

- 客户区 650 × 430，Windows 100% 缩放，微软雅黑 UI，统一标题、按钮、报告边界和提示。标题栏不计入截图。系统控件和绘制控件的字重、正文颜色、焦点框和滚动条仍有细微差异。
- 保留 External、Saved（含未保存提示）、Snapshot 三种 IPC 输入以及只读报告、100 项上限和 40 ms 轮询。每个窗口只执行一次诊断或等待用户选文件。新窗口使用独立 STA 线程显示同一 Win32 文件对话框，避免在 UI 回调里运行模态消息循环。Win32 基线保持原实现。
- 只读测试样本 [workbook1.xlsx](../../sample/workbook1.xlsx) 为 5,364 字节，SHA-256 为 `385f6971b3543ad8b688b7c0c056e870b9bb2b46c3afdbc09e030bf99b5f61f7`。用于突出窗口启动成本，不能推算大型工作簿的分析吞吐。
- 版本锁定在 [Cargo.lock](Cargo.lock)。实测环境为 Windows，使用远程桌面，未强制或核实各进程最终使用的硬件适配器。Rust 1.100.1，Release + Thin LTO，Python 3.13。

## 复现

在本目录使用 PowerShell 7、Windows MSVC Rust 工具链和 Python。Python 需已安装 numpy、Pillow、psutil。首次构建可能下载 Skia 构建产物。建议使用独立桌面，避免其他窗口遮挡。基准会连续在主屏右上方临时显示测试窗口、弹出文件选择框并取消，仅向测试子进程发送消息。

```powershell
./build.ps1
py -B bench.py verify
py -B bench.py xls
py -B bench.py measure
py -B bench.py steady
py -B summarize.py
```

- 单独运行可直接打开 `target/xlfix-win32.exe`、`target/xlfix-femto.exe`、`target/xlfix-skia.exe`、`target/xlfix-gp.exe`。无需注册 COM 或替换现有插件。程序未签名，仅用于本地评估。
- `./build.ps1 -InventoryOnly` 只统计本目录已有构建。可选 `-Test` 运行共享控制器的测试，`-TimeRelink` 以唯一 cfg 触发末级 crate 编译和链接。重跑会覆盖本目录同名结果，先保留需要对照的文件。
- [bench.py](bench.py) 会在看到测试进程可见顶层窗口后定位它，按进程和标题筛选窗口。截图仅保留测试窗口客户区。请勿在遮挡、锁屏、远程会话断开、系统缩放非 100% 时运行。
- [summarize.py](summarize.py) 校验试验轮数、构建哈希和分组，生成本地单 EXE ZIP 和 [汇总](results/summary.csv)。ZIP 以 Deflate 9 级压缩，不含安装器、代码签名、第三方授权材料和 Excel DLL。

另用 [workbook12.xls](../../sample/workbook12.xls) 逐版检查旧格式，脚本仅保存报告标题和候选计数。稳定期 CPU 复测每版再开一个新窗口，等待 5 秒后采样 16 秒，结果单列于 [steady.csv](results/steady.csv)。[summary.csv](results/summary.csv) 的 idle_core_pct 对应三次短时采样。

四版运行相同的 `cargo test --release --locked -j 8`，Slint 和 GPUI 分别加 `--features femto`、`--features skia` 和 `--features gp`。测试构建各采一次 Cargo 输出的完成时间，复用已编译的 Release 依赖。测试目标已有缓存时重跑将明显更短。

## 指标定义

| 指标 | 测量口径 |
| --- | --- |
| 功能核验 | [verify.csv](results/verify.csv) 与客户区截图。检查初始页、选择器弹出并取消、已保存版本、报告滚动、当前快照和文件缺失。滚动用鼠标滚轮消息，检查正文像素变化，并人工检查末行。 |
| 启动 | 每版先预跑两个场景各 1 次。随后两个场景各 20 次，每轮轮换首个框架，单进程串行。每次都在发起新进程前开始计时，经 stdin 发送真实 IPC 请求。预热样本单列。文件和系统缓存没有清空。 |
| visible_ms | 父进程发现按 PID 和标题匹配的可见 HWND 的时间。包含启动开销，不代表内容可用。 |
| painted_ms | 桌面合成画面中检测到白底、标题、主按钮、正文文字和完整报告下边框。Saved 额外检查报告中段有文字，计入诊断和进度轮询。截图轮询、桌面合成、窗口定位和调度都计入，不能视为 GPU 纯渲染耗时。 |
| 统计方法 | [raw.csv](results/raw.csv) 保留每条样本。启动取中位数与最近秩 P95，每组 20 次对应第 19 小值，对个别异常值敏感。 |
| 内存与 CPU | 每版 3 个独立初始窗口，画出后 0.8 秒取 Private Bytes 和工作集的中位数。每次再观测 3 秒，用进程用户态加内核态 CPU 增量除以累计墙钟时间，100% 表示一个逻辑核。受 Windows 时间粒度影响，读数为 0 只表示未观察到可分辨增量。不含显存、驱动进程和系统共享成本。 |
| 选择器 | 每版另开 5 次初始窗口，向选择按钮发送鼠标消息，到同进程原生对话框可见，取中位数。包含系统文件选择器，不含真实用户操作时间，也不代表 Excel Ribbon 回调。 |
| 开发与维护 | 统计窗口实现和必要适配，去空行、整行注释，两个新原型分别计入共用 shell。unsafe 仅统计显式块和 extern 入口的位置，不是安全评级。依赖由 cargo tree 取当前平台 normal、build 图，按包名与版本去重并排除根包，含共同引擎。 |

未测量重启系统后首次启动、Excel 宿主和 COM 回调、UDF、10,000 行虚拟表格帧率、多屏 DPI 切换、无 GPU/RDP 兼容矩阵、输入法、屏幕阅读器及长期维护工时。本次无需修改 Excel 注册表或打开真实 Excel。

