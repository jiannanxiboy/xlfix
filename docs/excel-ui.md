# Excel 与网页共用一套界面

[桌面版安装与验证](../clients/excel/README.md) · [网页版构建](../clients/web/README.md) · [引擎协议](client-v02.md) · [发布程序性能对照](../clients/startup-lab/results-v030/README.md) · [早期原型](../clients/startup-lab/README.md)

## 代码归属

两个安装包各自发布，产品界面只有一份。Excel 不连接线上站点，网页升级也不会悄悄改变已安装的插件。开发时在同一提交里改共享界面、构建和测试两个入口。发布时对照 `xlfix-web.json` 和 `desktop.json` 的 Web、SDK、引擎和协议版本。`ui_source_sha256` 覆盖同一份前端和 SDK 源码、两个入口、构建脚本及前端锁文件，`style_sha256` 覆盖实际产出的样式。比较测试要求这两个值一致，即使版本号相同也能发现漏构建。两个入口编译进不同的宿主代码，最终文件哈希各自独立。

| 要改什么 | 从哪里改 | 怎样防止分叉 |
|---|---|---|
| 布局、配色、弹窗、诊断报告、体积占用、筛选 | [App.vue](../clients/web/src/App.vue)、[components](../clients/web/src/components)、[style.css](../clients/web/src/style.css) | 两个入口都挂载同一个 App。桌面首屏在构建时重新绘制 |
| 选项默认值、明细草稿、单字符名称范围、失败和重试 | [job.ts](../clients/web/src/job.ts)、[presentation.ts](../clients/web/src/presentation.ts) | 只保留一套 Vue 状态机，桌面端不再维护规则列表和勾选状态 |
| 文件获取、引擎调用与副本交付 | [host.ts](../clients/web/src/host.ts)、[browser.ts](../clients/web/src/hosts/browser.ts)、[excel.ts](../clients/web/src/hosts/excel.ts) | 宿主接口按入口注入，浏览器不识别插件消息，插件不打包 Worker 或 WASM |
| 诊断规则、风险定义、性能观察、动作 ID | [xlfix-core](../crates/xlfix-core/src/client.rs) | Rust 原生和 WASM 走同一套规则和协议。原生通过 `client-diagnostics` 启用附加观察 |
| Excel 入口与当前工作簿 | [addin](../clients/excel/addin/src)、[启动管道](../clients/excel/src/lib.rs) | COM 对象只留在 Excel 所属线程，窗口通过单次请求获得明确输入 |
| 桌面权限、生命周期、另存、取消 | [protocol.rs](../clients/excel/desktop/src/protocol.rs)、[session.rs](../clients/excel/desktop/src/session.rs)、[storage.rs](../clients/excel/desktop/src/storage.rs) | 页面拿不到路径，也不能要求覆盖、删除或打开任意目标 |

```mermaid
flowchart TD
    UI["同一个 Vue App、组件库和 useJob"]
    UI --> Browser["浏览器入口 / browser.ts"]
    UI --> Desktop["Excel 入口 / excel.ts"]
    Browser --> SDK["SDK Worker + WASM"]
    Desktop --> Bridge["WebView2 本地消息 / session.rs"]
    Excel["bg → 打开 bg"] --> Picker["独立 Win32 首屏与系统选择框"]
    Picker --> Bridge
    Bridge --> Native["Rust 任务线程 / Book"]
    SDK --> Core["xlfix-core / client v0.2"]
    Native --> Core
    SDK --> Blob["浏览器下载"]
    Native --> File["系统另存框 + 同目录暂存 + 拒绝覆盖"]
```

## 从点击到可用

1. Ribbon 的唯一按钮只传 `External`。没有 Excel 进程时可以直接启动 EXE。启动不读取活动工作簿，不创建 WebView2 进程。
2. [surface.py](../clients/excel/desktop/surface.py) 用锁定的浏览器工具链渲染真实首页，输出浅色和深色、1 倍和 2 倍的绘制资源，以及拖放区域、选择、帮助和主题按钮的矩形和无障碍名称。等待画面取自同一页面在 `present` 前的状态。构建会检查两套主题和倍率的按钮位置、命令及外部请求。新增可见按钮、链接或输入框但未更新原生入口时，构建会失败。界面文案和排版继续在 Vue 中维护。运行时 [entry.rs](../clients/excel/desktop/src/entry.rs) 负责实际 Win32 按钮、键盘、主题和文件拖放。
3. 选择文件时先显示系统文件框，随后在框内等待用户操作的时间里创建 WebView2。帮助和调整窗口尺寸也可触发加载。直接拖入文件、已保存版本和编辑快照会让原生扫描与 WebView2 初始化并行。主题切换本身不启动浏览器。
4. 页面发 `ready` 核对桥接版本和引擎协议。选择框还在时，页面准备一个不可交互的任务视图，暂停动画，避免重复绘制首页插画。关闭选择框后由 `present` 放行显示，首个内容绘制和后续动画帧到达后发 `painted`。原生入口保留到交接时刻，鼠标仍按下时推迟交接。诊断页另发 `review`。进程创建、窗口可响应和诊断就绪是三个不同的测量点。
5. WebView2 加载的是本次构建内嵌的完整文档。禁用新窗口、下载、外部导航、通用宿主对象和默认脚本对话框。页面策略限制为经哈希核对的脚本和样式，禁止网络连接。没有本机 HTTP 监听端口。浏览器运行时仍使用自己的本地用户数据目录。

## 消息与文件安全

- 页面消息协议为 `bridge: 1`，与 Excel 启动管道和核心 `protocol_version` 分开演进。页面只接收本次选择的文件名、字节数、来源、能力和窗口内的 `ticket`。一次只允许一个未完成的请求，`request` 从 2 开始递增。迟到的响应和旧工作簿的操作无效。控制消息有长度上限，反序列化拒绝未知字段。
- 文件只来自系统选择框、Win32 拖放、WebView2 附带的[文件对象](https://learn.microsoft.com/microsoft-edge/webview2/reference/win32/icorewebview2file)或 Excel 启动管道。拖放时页面通过 [postMessageWithAdditionalObjects](https://learn.microsoft.com/microsoft-edge/webview2/reference/javascript/webview) 传送 File 引用。Rust 不接收页面提供的任意路径或工作簿字节。运行时不支持该能力时仍可使用系统选择框。
- 原生 [Book](../clients/excel/desktop/src/engine.rs) 持有工作簿、普通方案和包含单字符名称的扩展方案。`execute` 只接受当前方案类型、已选 ID 和明确确认的有损 ID。保存框之前排除重复、未知、过期或未经确认的动作，引擎再根据输入指纹和实际诊断重建候选。性能证据只用于展示。
- 用户取消另存或预检发现已有文件时，页面返回当前方案并保留勾选。实际写入前检查 Windows 文件身份、时间、长度和内容指纹，文件先写入目标目录的临时文件，落盘同步后再次核对原件，用禁止覆盖的操作发布。提交与取消竞争同一个原子状态，提交已经开始时以实际结果为准。关闭窗口会等后台任务清理。发布后释放输入会话，仅保留“打开所在文件夹”需要的目标，切换文件或返回首页时清除。
- 任务进度和匿名步骤使用有界队列。积压时可以丢弃中间进度，最终结果通过线程句柄单独交付。原生日志标明宿主类型，不填造浏览器内存统计。日志核验覆盖文件名、工作表名、定义名称和动作 ID。
- 不在发行程序中强制浏览器实验参数，例如 `--disable-gpu`。这些参数用于诊断，支持范围和行为可能随运行时变化，见[微软的 WebView2 参数说明](https://learn.microsoft.com/microsoft-edge/webview2/concepts/webview-features-flags)。

## 日常修改流程

```powershell
# 仓库根目录，首次准备依赖见 clients/excel/README.md
npm run build --prefix clients/web
py -B clients/web/test_web.py --history --large
./clients/excel/build.ps1 -Check
py -B clients/excel/desktop/test_page.py --compare-web
```

CI 同时验证网页和桌面。`desktop/test_page.py` 从合成工作簿获取 Rust 实际产生的消息，再由离线浏览器回放，验证两种宽度下的方案、报告、体积明细、有损确认、另存拒绝和日志脱敏。`--compare-web` 会把同一份合成文件交给真正的浏览器 Worker 和 WASM，核对构建指纹、每条规则的默认选择，逐字段比较诊断、性能证据、体积明细以及两套预览方案，再逐字节核对默认修复副本。该测试不需要 Office，不能代替 Windows 对话框、真实 COM 或 Ribbon 自动加载验收。发布前在 Windows 上追加 [Excel 实机流程](../clients/excel/README.md#源码构建和复测)。

界面变更通常只改共享组件。新增引擎能力时同步修改 Rust 契约、SDK 类型、两个宿主实现和回归样例。仅 Excel 需要的操作放在桌面适配器与受限的原生命令中。若将来希望在已打开的窗口里读取当前 Excel 编辑内容，需要增加回到原 Excel 实例主线程的请求通道，不能靠窗口猜测当前的 Excel 实例。

## 0.3.0 本地验证记录

本次在 Windows 11 x64 上，从打包后的目录直接加载 DLL。没有切换已有注册。对照机器、程序散列、轮次和计时点见[实测记录](../clients/startup-lab/results-v030/README.md)。

| 检查范围 | 结果 |
|---|---|
| 同一文件交给网页 Worker 和插件原生引擎 | 合成工作簿的诊断、性能证据、体积明细、两套预览、默认勾选及默认副本一致 |
| 本地回归集 | 原生客户端逐件校验 15 份原件未改动，副本与已核验输出一致。网页在 15 份原件和 15 份副本上遍历全部 14 条规则 |
| 真实桌面窗口 | 从首屏拖入合成工作簿进入诊断页。深色主题在取消选文件后保持一致。未确认风险、取消另存、同名冲突均未写入，选择新目标后成功 |
| Excel 16.0.20625 x64 | 隔离实例通过已解压 DLL 检查 Ribbon XML 并由 IDispatch 调用其中的 `OpenBg`。验证 3 次外部文件、1 次新工作簿快照、XLS 和 XLSX 各自的已保存文件与编辑快照，以及 Excel 退出后的快照另存，共 9 次校验 |
| 后续环境验收 | 新版注册后的 Ribbon 自动加载与真实点击、物理低配机、不同显示器缩放、读屏与企业策略仍需在相应目标环境验证 |

当前 Ribbon 保持单按钮。编辑快照和已保存版本继续由自动化接口传入，窗口内的选择文件与拖放读取磁盘版本。
