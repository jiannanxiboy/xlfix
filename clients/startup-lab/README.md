# xlfix · Excel 窗口启动实验

当前客户端已经采用原生入口和本地 Vue 页面。查看 [0.3.0 与 0.2.1 发布程序实测](results-v030/README.md)、[安装说明](../excel/README.md)或[架构与同步策略](../../docs/excel-ui.md)。

以下是移植前的实验记录。比较基准为 0.2.1 Slint，02 至 06 均为当时的只读原型。[离线对照页](compare.html)、[逐轮数据](results/)和[汇总](results/summary.csv)都对应这一历史实验，和正式客户端的测量方式不同。实验不注册 COM，不替换插件，也不要求运行 Excel。

## 原型实验结论

当时的 [Excel 功能区入口](../excel/addin/src/lib.rs) 打开独立窗口，让用户选择外部工作簿。**若保留这一流程，优先试 04 按需加载。** 选择时才需要启动浏览器，诊断与方案页面直接复用 Vue。若产品要求点开后所有控件立即可用，或计划让用户一键处理当前工作簿，Slint 的优势更大。

下表是从创建进程前到屏幕出现按钮的毫秒数。斜线两侧是 30 轮中位数和 P95。CPU 限制组只用了两个能效核，其他硬件相同。完整首页列只列出两核组的中位数。

| 程序 | 全核按钮 | 两核按钮 | 两核完整首页 |
|---|---:|---:|---:|
| 01 · 0.2.1 Slint | 109 / 174 | 129 / 145 | 129 |
| 02 · 直接 WebView2 | 838 / 911 | 2,312 / 2,674 | 2,312 |
| 03 · 原生入口并行加载 | 83 / 148 | 92 / 108 | 2,388 |
| 04 · 原生入口按需加载 | 89 / 136 | 87 / 111 | 选择时开始加载 |
| 06 · 并行加载，软件渲染 | 88 / 141 | 96 / 119 | 944 |
| 命令行 `--web --software` | 458 / 490 | 866 / 930 | 866 |

**不同批次有明显波动。** 另一个时段的 10 轮交替复测中，默认 WebView2 常规启动的完整首页为全核 504 ms、两核 1,137 ms。同一时段指定不主动激活窗口时分别为 485 ms、1,085 ms。两种参数的差距远小于跨时段差距，无法仅靠启动参数解释波动。上表保留最初 30 轮的结果。[复测数据](results/display.csv) 单列，未合并取平均。

两核组有三点值得关注。

- **首次启动。** 每次使用空的 WebView2 数据目录，10 轮中位数为 Slint 118 ms，默认 WebView2 2,601 ms，软件渲染 1,025 ms。操作系统仍有文件缓存。切勿把这些数字用作其他电脑的保证。
- **可见与可用。** 30 轮直接启动组的窗口在 29 ms 可见，WebView2 控件在 455 ms 创建，Vue 在 882 ms 挂载，屏幕上的选择按钮到 2,312 ms 才出现。各阶段分别取中位数。单看窗口句柄或前端事件会低估等待。
- **常驻成本。** 完整页面隐藏一秒再显示，默认 WebView2 约 38 ms，Slint 约 66 ms。保留默认 WebView2 首页的进程树约需 210 MiB 私有内存，软件渲染约 119 MiB，Slint 约 6.5 MiB。04 在打开选择器前约 4.4 MiB，使用诊断后也会承担浏览器成本。因此演示默认关闭就退出。

### 选文件会掩盖多少等待

下面是从启动到方案可见的总耗时，单位为毫秒。每格 7 轮，取中位数。测试看到按钮就点击，在选择器就绪后停留 0.1 秒或 1.5 秒。所有耗时都包含这段时间。

| 模拟操作 | CPU | 01 Slint | 02 直接 | 03 并行 | 04 按需 | 05 按需软件渲染 |
|---|---|---:|---:|---:|---:|---:|
| 停留 0.1 秒 | 全核 | 766 | 1,240 | 1,093 | 1,355 | 1,110 |
| 停留 0.1 秒 | 两核 | 1,191 | 2,390 | 2,230 | 2,377 | 2,016 |
| 停留 1.5 秒 | 全核 | 2,193 | 2,587 | 2,276 | 2,216 | 2,211 |
| 停留 1.5 秒 | 两核 | 2,453 | 3,643 | 3,424 | 2,510 | 2,434 |

若在选择器停留 1.5 秒，按需版全程中位数仅比 Slint 多约 23 ms（全核）或 57 ms（两核）。慢的轮次仍有体感差异。两核组从确认到方案出现，04 最慢的一次用了 922 ms，Slint 最慢的一次为 321 ms。样本量仅 7 轮，不能据此承诺尾部延迟。

若只在选择器停留 0.1 秒，两核下 04 约 675 ms 就能操作选择器，点确认后仍要等 1,549 ms 才看到方案。Slint 分别为 771 ms 和 302 ms。03 虽然按钮出现得早，立即点击后两核上的选择器要到 1,642 ms 才能响应。应该用从启动到看到处理方案的时间来判断收益。

若跳过选择器，由启动管道直接给出同一份小工作簿，两核下 Slint 约 122 ms，默认 WebView2 约 1,316 ms，软件渲染约 951 ms。此路径供对照，当前功能区没有此按钮。

## 体验哪些差异

| 本地程序 | 启动时的行为 |
|---|---|
| `00-Compare.exe` | 另一台 Windows 电脑上的快速对照。等待回车，检测标题和选择按钮，输出首轮及五轮复测中位数。无需开发工具。 |
| `01-Slint.exe` | 从本仓库完整构建的 0.2.1 Slint 软件渲染客户端。保留原有另存功能。 |
| `02-WebView2.exe` | 加载一个本地 Vue 页面。等 WebView2 真正显示按钮后，用户才能选文件。 |
| `03-Parallel.exe` | 先提供原生选择入口，同时初始化 WebView2，首次内容绘制后切换到 Vue。 |
| `04-OnDemand.exe` | 先提供原生选择入口。等系统选择器可见再启动 WebView2，移动窗口也会触发初始化。 |
| `05-OnDemand-Software.exe` | 按需加载，附加软件渲染实验。 |
| `06-Parallel-Software.exe` | 并行加载，附加软件渲染实验。 |

另用随包的 00 完整测试了 6 轮。[便携测速输出](results/portable.txt) 中第一次启动 01、02、04 的按钮分别在 482、962、174 ms 出现，接下来 5 轮的中位数分别为 115、840、79 ms。每个程序的首次值只有 1 个样本。便携工具按双击启动的路径运行，使用更小的画面采样区域，未设置 CPU 限制。这 30 次简测没有混入上面的 826 次正式试验。

02 到 06 是相同的可执行文件，按文件名选择模式。使用系统 WebView2 Runtime，未捆绑浏览器。没有注册服务或开机预热。跨进程只传诊断数据、预览方案、进度和少量指令。**演示版只读**，能选本地文件、诊断、检查方案、勾选、打开明细和返回。没有接入写出副本、当前 Excel 实例、拖放、细分日志或性能报告。请使用可信的本地 XLSX 或 BIFF8 XLS。程序未签名，仅供本地评估。

## 怎样实现

- [bundle.mjs](bundle.mjs) 以生产模式编译 Web 工作区的真实入口、Vue 组件和样式。构建时替换浏览器任务适配层以及少量演示文案和按钮。模板发生不兼容变化时构建会失败。这个挂接方式仅用于原型，正式版本直接从 [Web 入口](../web/build.mjs)构建并注入宿主适配器。
- [surface.py](surface.py) 离线渲染同一个 Vue 首页，导出浅色、深色和悬停、等待状态，以及选择区域的几何信息。[first.rs](src/first.rs) 用临时 Win32 控件绘制这些资源并响应真实鼠标与回车。它没有独立重写布局，也不会载入上一次工作簿的画面。Vue 接管前只有选文件功能，不能视为完整网页已经可用。高 DPI 下初始图像可能偏软，这个原型没有覆盖所有缩放和读屏场景。
- [web.rs](src/web.rs) 直接使用 WebView2 COM，异步初始化一个控件。页面嵌入 EXE，内联脚本和样式按散列限制，关闭外部导航、默认弹窗和宿主对象。页面不提交路径。用户点“选择文件”后，由主窗口通过消息循环打开与原客户端相同的 Windows 对话框。浏览器进程仍可能进行运行时自身的系统活动。
- [diagnosis.rs](src/diagnosis.rs) 使用插件的 [Source::open](../excel/desktop/src/storage.rs)、`session.inspect()` 和 `preview()`。解析、文件身份检查、取消和输入并行度沿用原生端，整份文件不复制到 WebView2。仅对原生启动管道中的 External 和 Saved 请求作对照。未启动 WebView 时收到 Saved 会直接加载界面并并行诊断。
- 关掉窗口会退出进程。再显示已隐藏窗口的测试仅评估可能的加速上限。普通演示使用 `%LOCALAPPDATA%\xlfix\StartupLab` 下的独立运行时目录，开发测试在被忽略的 `out/` 下隔离运行。

## 复现历史构建

[build.ps1](build.ps1) 从本地 Git 提交 `1195a3c718ee1c3649a998d102ee79817e964423` 导出旧版客户端和依赖源码到被忽略的 `out/v021`。需要本地包含该提交的仓库。`-PrepareOnly` 只准备源码。这样重跑实验不会把新版桌面程序标成 Slint，也不会改动当前工作区的源码和发布文件。

Windows x64，PowerShell 7.3+，MSVC 和 Windows SDK，Rust stable，Node 22，Python 3.11+。测试依赖 Playwright、Pillow、psutil 和 NumPy。首次需要下载依赖。运行时安装可参阅[微软 WebView2 分发说明](https://learn.microsoft.com/zh-cn/microsoft-edge/webview2/concepts/distribution)。

```powershell
Set-Location clients/startup-lab
py -m pip install playwright Pillow psutil numpy
py -m playwright install chromium
./build.ps1
./package.ps1
```

`package.ps1` 默认生成 `dist/xlfix-startup-demo` 和同名 ZIP。输出已存在时使用 `-Output` 指定新位置。它只复制明确列出的程序、说明、程序校验值和依赖许可文本。客户端和页面与留存指纹一致时，还会附上 `compare.html`。源代码构建后也可以直接运行下面的命令。

```powershell
./out/v021/clients/excel/target/release/xlfix_desktop.exe
./out/v021/clients/startup-lab/target/release/xlfix-startup.exe --web
./out/v021/clients/startup-lab/target/release/xlfix-startup.exe --fast
./out/v021/clients/startup-lab/target/release/xlfix-startup.exe --defer
./out/v021/clients/startup-lab/target/release/xlfix-startup.exe --defer --software
```

软件渲染试验仅对当前 WebView2 环境指定 `--disable-gpu`，没有更改系统浏览器设置。微软将[浏览器参数](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/webview-features-flags)定位为测试与排查手段。此选项的收益与远程桌面、驱动和渲染路径相关，不能外推到全部设备。

## 复现实验

使用空闲的交互式桌面，主屏 100% 缩放，建议至少 1366 × 900。测试会临时在屏幕上显示和关闭很多窗口，并在流程测试中弹出文件选择器。不要在操作其他应用时运行。仅向测试启动的窗口发送控制消息，不移动系统指针、不使用剪贴板。首屏与内存测试无需工作簿。完整流程另需本项目私有的 `sample/workbook1.xlsx`。

```powershell
# 导出无工作簿内容的首页截图
py -B bench.py slint web defer
# 仅首屏、首次配置和空闲占用
./series.ps1 -Cases home,fresh,idle,display -Output out/replica
# 在同一目录补齐其他组，校验构建指纹
./series.ps1 -Cases quick,flow,saved,reopen -Output out/replica
# 验证诊断、选择、明细、返回、切换主题和样本哈希
py -B verify.py
# 输出汇总与复查页。本机环境不同可直接读取 summary.csv
py -B report.py out/replica --images out --output out/replica/compare.html
py -B verify_report.py out/replica/compare.html
```

[measure.py](measure.py) 逐轮轮换顺序。所有类别都使用相同版本的原生核心。程序间显式等待退出，避免前一轮仍存活的浏览器进程污染新样本。初始页每组热身一次，原始数据中用 -1 标记，汇总剔除。用 Windows 性能计数器计时。中位数使用中间两项的均值，P95 使用最近秩，30 轮取第 29 项。少于 20 轮的组只报告中位数。

| 原始文件 | 测量内容 |
|---|---|
| [home.csv](results/home.csv) | 30 轮。计时点在创建进程前，使用原管道的 External 请求。先记录可见窗口，再基于实际桌面中标题和主按钮的颜色、对比度检测首屏。并行组还要看到 Vue 帮助及主题控件。按需组始终停在原生入口。 |
| [fresh.csv](results/fresh.csv) | 10 轮。每轮新建一个空 WebView2 用户目录，确认运行时在该目录初始化，退出后清理。没有清空操作系统缓存或重启设备。 |
| [idle.csv](results/idle.csv) | 5 轮。完整首页稳定 1 秒后汇总宿主与子进程的 Private Bytes。按需版停在选文件前。工作集求和可能重复计入共享页。 |
| [quick.csv](results/quick.csv) 与 [flow.csv](results/flow.csv) | 各 7 轮。检测到主按钮后立即点击。文件选择器包含名称框、确认按钮且能响应消息后，分别停留 0.1 秒与 1.5 秒，提交同一工作簿，检查诊断页实际内容。 |
| [saved.csv](results/saved.csv) | 10 轮。通过与插件相同的启动管道直接提供磁盘工作簿路径，比较启动到处理方案真正可见的时间。 |
| [reopen.csv](results/reopen.csv) | 5 轮。已就绪窗口先隐藏 1 秒，`total_ms` 从重新显示前计到完整画面出现。进程一直存活。 |
| [display.csv](results/display.csv) | 10 轮。将常规显示与不主动激活窗口（后缀 `-bg`）交替运行，检验首屏结果对显示方式的敏感程度。 |

### 计时边界

- 本轮环境为 Windows，远程桌面，100% 缩放。运行时版本 159.0.4402.78。窗口客户区 990 × 700。二核组仅允许程序和子进程使用两个独立能效核，取样时核查了实际亲和性。没有模拟低内存、慢盘、物理显示器或低端 GPU。
- 首屏组使用不主动激活的窗口启动参数。显示方式复测组交替使用两种参数，遇到遮挡时会再次请求将测试窗口置顶。其余组使用正常显示参数。遮挡时不采信画面，必要时重新启动当轮。DWM 合成、轮询、Windows 调度和截图采样的耗时都包含在实测内。几十毫秒以内的差异需谨慎解读。两次首屏状态间没有采到空白，不等于逐帧证明没有闪烁。
- `visible_ms` 只表示句柄可见。`button_ms` 表示可辨认的标题和按钮，另用流程组真正点击。Web 组的 `internal_loaded_ms`、`internal_painted_ms` 是内部事件，未拿来代替首屏。按需组最早能选文件的时刻不代表 Vue 已加载。每次的窗口大小、样本和引擎相同，界面和默认勾选行为仍有差异。
- 数据不含 Excel 启动、Ribbon 回调、`SaveCopyAs`、另存副本或远程终端的网络传输延迟。5,364 字节样本用来凸显启动开销，不能推算大文件吞吐。性能诊断和细分日志均未纳入此次原生实验。
- [构建指纹](results/build.csv) 记录本轮的实际二进制及页面。桌面端、引擎和 Web 取实验构建时的工作区版本。后续开发改变这些文件时请重新构建并留存新的测试结果。[环境说明](results/environment.json) 仅用于本轮离线报告，复测可在新目录中附上自己的设备信息。
