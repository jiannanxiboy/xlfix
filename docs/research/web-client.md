# xlfix Web 客户端架构选型

2026-12-23 · 设计建议与本机验证 · [第五阶段需求](../../TODO.md) · [客户端协议](../client-v02.md) · [引擎架构](../architecture.md)

**实施进展**　下文保留原型选型时的记录。后续[Web 客户端](../../clients/web/README.md)已采用 Vue、shadcn-vue、Tailwind CSS 和 Vite，修复了任务清理和页面恢复问题，并将分块输入上限扩展至 1 GiB。[Excel 客户端](../../clients/excel/README.md)现已支持执行和另存。

**建议首版用 TypeScript、原生 HTML/CSS 和一个专用 Web Worker，在浏览器内运行 Rust 编译的 WebAssembly。** 将界面、SDK、Worker 和引擎打进同一个 HTML。在线版由独立 HTTPS 静态站点分发，离线版下载这份文件后直接打开。Excel 插件继续走原生 Rust 路径。两端共享源码和行为约定，各自携带引擎，独立安装、升级和回滚。

首发假设为桌面 Chromium 和 Edge，处理可信的 XLSX 和 BIFF8 XLS。这里的离线重启指关闭浏览器后能断网打开已下载的 HTML。如果必须从原网址断网重启，需要额外设计站点缓存，见下文。

## 共享到哪一层

```text
xlfix-core · client::Session
├── xlfix-wasm   ← 专用 Worker ← @xlfix/sdk ← TypeScript 页面 ← 选取或拖放文件
└── xlfix-native ← 独立桌面进程 ← Excel Ribbon 提供本机路径或编辑快照
```

- **共同引擎**　两条路径都进入 [xlfix-core 的 client::Session](../../crates/xlfix-core/src/client.rs)。格式预检、规则目录、诊断、计划、风险、确认校验、写前复核、压缩和体积回退都留在 Rust。动作身份和执行结果以[核心协议实现](../../crates/xlfix-core/src/client/plan.rs)为准。新规则在核心实现一次，客户端按能力声明显示，文案可以各自本地化。
- **Web 适配**　沿用 [xlfix-wasm](../../crates/xlfix-wasm/src/api.rs) 的 `wasm32-wasip1` 目标。[Worker](../../packages/sdk/src/worker.js) 提供受限的 WASI 导入和[内存文件句柄](../../crates/xlfix-wasm/src/host.rs)，没有通用文件路径或网络接口。主线程把浏览器的 `File` 交给 Worker，接收进度、结构化结果和可下载的 `Blob`。仅引擎模块用 Base64 嵌入，工作簿不转 Base64 或 JSON。
- **Excel 适配**　[桌面进程](../../clients/excel/desktop/src/main.rs)调用 [xlfix_native::open_client](../../crates/xlfix-native/src/lib.rs)，处理本机路径和 Excel 提供的快照。现有[插件原型](../../clients/excel/README.md)只调用诊断，修复执行尚未接入。跨端执行对照使用原生引擎。只有输入字节相同时才比较动作 ID 和输出，编辑快照和磁盘原件可能不同。

Web 不需要安装 Excel、COM 组件、CLI 或本机服务。Excel 不需要浏览器 SDK、Web 域名或在线版本检查。协议 v0.2 是两种本地调用共同遵守的数据约定，运行时两端无需通信。

## 为什么选单文件和单会话

| 选择 | 对当前产品的影响 |
|---|---|
| 单文件 HTML + 专用 Worker | 同一个文件可静态托管、内网镜像和断网打开。内嵌引擎增大传输量，更新时需替换整个页面 |
| 拆分 JS、Worker 和 WASM | 可独立缓存引擎。引入多文件加载、离线包和版本组合测试，首版收益有限 |
| 在线站点加 Service Worker | 可为已访问过的站点设计断网重开。增加安装、缓存失效、旧标签页和回滚测试，不能替代首次完全离线分发 |
| 由网页调用本机原生服务 | 可沿用更高的原生资源上限，但每台机器都要安装并维护服务，网页失去独立运行能力 |
| 远端 API 处理工作簿 | 需要发送用户数据，排除 |

本次重建的 HTML 为 4,122,835 字节，内含 3,069,337 字节的 WASM。对 HTML 用 gzip 级别 6 压缩后为 1,500,147 字节。独立 WASM 同法压缩为 1,022,478 字节，尚未包含外部页面和脚本。首版接受这一传输成本，优先保证一次加载后无需再取代码。若后续更新频繁，再根据实际流量和首屏耗时评估拆包。

**每个标签页一次只处理一个文件，每个文件只完整分析一次。** [SDK](../../packages/sdk/src/index.ts)每次只接受一个未完成请求。同步 Rust 调用留在 Worker，主线程保持响应。首次分析会预检、校验完整性并扫描可选规则，切换选项时重新打开文件会重复支付这部分成本。

| 样本 | 输入 MiB | 分析中位数 ms | 执行中位数 ms | 浏览器私有内存峰值 MiB | 会话内预览 P95 ms |
|---|---:|---:|---:|---:|---:|
| 8 | 121.07 | 4,137 | 392 | 334.46 | 0.2 |
| 13 | 64.20 | 5,707 | 145 | 238.79 | 0.2 |
| 15 | 55.53 | 2,508 | 407 | 232.69 | 0.2 |

Windows x64，Chromium 148.0.7778.96，v0.2 原型。每件三轮，新浏览器、默认优化、Excel 兼容压缩，九次诊断、计划、实际动作和下载字节均与冻结基线一致。时间取 Worker 分阶段计时，不含用户操作及下载落盘。内存取[采样脚本](../../tools/experiments/wasm/verify.py)观测到的浏览器进程私有字节之和的最大值，可能漏掉瞬时峰值。

预览另测。断网加载 SDK，先读能力再分析，每份文件在同一会话中交替调用 `preview({scope: "repair"})` 和 `preview({scope: "optimize"})` 共 30 次。用 `performance.now()` 计量调用至 Promise 完成，取排序第 29 项，精度受浏览器计时分辨率限制。每个结果均核对默认计划，每份只发出一次 `inspect`。不含列表绘制，也不能推断任意复杂计划耗时。首轮优化重点是控制重复分析和大列表渲染。

## Web 客户端如何落地

建议在 `clients/web/` 独立建包，保留[实验页](../../tools/experiments/wasm/README.md)作对照。一个页面按任务状态更新，使用严格 TypeScript、原生表单控件和 CSS。当前的文件选择、计划表格、确认与下载不需要路由、服务端渲染或全局状态库。建议用 esbuild 在构建时合并模块，复用现有 WASM 编译和 CSP 散列生成逻辑。正式页面不展示实验压缩开关。

| 建议模块 | 职责 | 单独测试的场景 |
|---|---|---|
| `src/job.ts` | 任务状态、当前选择、确认记录、错误恢复 | 选择变化后撤销确认，忽略旧任务事件 |
| `src/engine.ts` | 包装 SDK，管理单个会话、Worker 和预览顺序 | 只分析一次，连续切换选项，取消与完成同时发生 |
| `src/view.ts` | 渲染诊断、动作、进度和结果，收集用户操作 | 键盘选择、超长名称、大量动作分页及完整风险提示 |
| `src/files.ts` | 选取与拖放、下载命名、对象 URL 的创建和撤销 | 换文件、清空、返回页面后无旧文件信息 |

1. **选择与分析**　启动时初筛浏览器能力。新建会话后读 `session.capabilities()`，核对协议、版本、限制和规则目录。将文件交给 `analyze(file)`，保留两份默认计划。界面按阶段显示进度，仅在总量可靠时显示百分比。
2. **筛选与确认**　默认从仅修复开始。切换默认档位直接读返回的计划。自定义目标、可选规则和名称范围走 `preview(options)`。快速变更多次时串行处理，只显示最后一次选择的结果。用动作 ID 选删整项，保留引擎返回的字段，逐项说明对象、数量及影响。变更文件、策略或选中项后清空旧确认。有损动作默认未确认。
3. **执行与下载**　将选中计划和恰好覆盖已选有损动作的确认 ID 传给 `execute`。Worker 重读输入，核心复核 BLAKE3、动作和确认。成功后根据 `data.applied`、`status` 和独立标志说明实际结果，包括部分执行、原样复制、优化回退和修复增大。只提供同格式、带后缀的新文件下载。显示“副本已就绪”，最终保存路径和同名冲突由浏览器管理。
4. **取消与重试**　用任务编号隔离旧回调。取消时终止 Worker，拒绝迟到结果。预览选项错误或缺少确认可在同一会话修正。换文件、取消、输入变化和写出失败后新建会话。完成后 SDK 会终止 Worker，下载 URL 由页面在清空或离开时撤销。
5. **资源不足**　当前 Web 输入上限 128 MiB，临时页 192 MiB，WASM 线性内存 256 MiB，请求 JSON 8 MiB。Worker 复用一份压缩输入快照，按 64 KiB 页暂存输出。浏览器总内存还包括 JS、Blob 和运行时。上限内也可能失败。超限时提示改用本机原生 v0.2 入口，原生输入上限为 1 GiB。禁止自动上传或调用本机端口。格式和解压限制见[协议](../client-v02.md#格式和资源边界)。

## 不上传如何验收

**在线访问会向静态站点请求程序，站点能看到 IP、请求时间等访问元数据。** 工作簿、文件名、大小、内容指纹、表名、外链、诊断、动作、错误上下文和结果均不得进入请求、查询串、日志或遥测。要求连访问信息也不外发的环境，应通过受信渠道取得离线文件，在断网环境运行。

- **页面和 Worker**　沿用[现有 CSP](../../tools/experiments/wasm/index.html)，默认拒绝资源，脚本和样式按最终字节散列放行。只允许 Blob Worker 和 [WASM 编译](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/script-src#unsafe_webassembly_execution)。Blob Worker [继承创建者的策略](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy#csp_in_workers)。用 [`connect-src 'none'`](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/connect-src) 禁止脚本连接，同时禁止表单提交、外部资源和改写基址。不接入第三方脚本、远程字体、错误上报、CSP 报告或在线更新探测。
- **文档数据**　文件名、对象名和诊断只作为纯文本显示，无自动跳转或外链解析。禁止将任务内容写入 URL、浏览历史状态、Web Storage、IndexedDB、Cache Storage 和控制台。专用 Worker 只是任务隔离，CSP 也无法保证托管方没有替换整页代码。浏览器扩展、操作系统缓存和下载目录同步需另行管理。
- **托管**　使用专用源，避免其他应用的脚本、Cookie 和已有 Service Worker 控制该页。仅静态 GET/HEAD，关闭目录列表、脚本注入和资源重写。响应头增加 [`Content-Security-Policy: frame-ancestors 'none'`](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/frame-ancestors)、`Referrer-Policy: no-referrer` 和 `X-Content-Type-Options: nosniff`。线上发布后还需在实际域名复测，防止代理或平台注入代码。
- **发布测试**　合成工作簿带唯一标记。在线允许一次固定 HTML 导航，随后监控整个浏览器上下文中的请求、WebSocket、导航、策略违规、日志及存储，覆盖成功、失败、取消、换文件、清空和关闭。离线以新浏览器直接打开只含 HTML 的目录，验证诊断到实际下载，检查原件不变。用合成数据测部署环境，私有样本始终留在本机。

## 当前原型的验证结果和缺口

本机使用 Playwright 1.60.0。重建 HTML 的 SHA-256 为 `48608357b826848a0379f963d8ecf3c33c293cc0f820eaf022d19229d06045ae`。以下记录验证实验页，尚未发布正式站点。

- SDK 7 项测试和 15 份私有样本自定义计划回放通过。模拟 HTTPS 源加载 HTML 后新增请求为零，离线 HTTP(S) 和 WebSocket 请求为零。取消分析、取消执行、临时页耗尽、输入变化、重复运行与体积回退通过。30 组默认计划的既有记录见[跨端验收](../client-v02.md#本轮验收结果)。
- 另将同一 HTML 单独复制到空目录。在 Chromium 148.0.7778.96 和 Edge 159.0.4402.72 中各测一次回环地址静态托管、两次全新浏览器断网打开本地文件。给合成 XLSX 添加 `copies='0'`，六次下载均改为 1，副本字节相同且原件未改。托管测试只收到一次页面 GET，完成时未发现站点 Cookie、Web Storage、IndexedDB 数据库、Cache Storage 缓存或 Service Worker 注册。此项只检查该测试流程的可见状态。
- **清空后仍有文件名**　[当前页面](../../tools/experiments/wasm/app.js)撤销了下载 URL，但隐藏链接的 `download` 属性仍含旧文件名。两个浏览器均复现。清空时同时移除 `href`、`download`、文件引用、派生文字和选中状态。
- **返回后会话失效**　在 Chromium 允许前进后退缓存，诊断至预览后导航到同源空页再返回，确认 [`pageshow.persisted`](https://developer.mozilla.org/en-US/docs/Web/API/Window/pageshow_event) 为真。界面仍有旧文件名和预览状态，`pagehide` 已释放会话并撤销页面级 Worker URL，重选后诊断失败。临时构建改为按任务创建 Worker URL、离开及缓存恢复时重置为空闲状态，并清除下载属性。相同步骤可重新诊断、下载和清空。此验证未改动仓库原型。

## 独立发版与实施顺序

1. **先建 Web 发布包**　从根 Cargo 锁文件构建 `xlfix-wasm`，锁定 SDK 和前端构建依赖，生成自包含 HTML。在线入口和离线附件复用同一份字节，附件通过静态下载地址分发。只发布允许的文件，避免直接托管仓库或混放 Excel 包的整个 `dist/`。附带版本清单，记录客户端、核心、协议、SDK、源码提交及产物 SHA-256，通过可信渠道分发校验信息。
2. **补全交互和页面释放**　先修复上述状态残留，补充动作筛选、确认、真实进度和失败重试。增加刷新、导航恢复、取消后立即换文件、旧回调迟到和超大动作列表用例。维持单线程和默认 Excel 压缩。[快速压缩对照](wasm-v01.md#压缩兼容性)已改变样本 11 的回退结果。
3. **拆分发布，联合回归**　Web 独立发 HTML，Excel 通过[独立工作区及打包脚本](../../clients/excel/package.ps1)发 Windows 包。只改界面可单独发版。核心或协议变更时，在两个锁文件下核对核心依赖和能力，对共同支持的输入比较诊断、动作 ID、风险、确认、错误、实际结果和输出 SHA-256。版本不兼容就重新生成计划。保留版本化文件，线上原子切换入口，回滚指回上版。离线版保留旧文件供切换，运行中的任务不热更新。
4. **按需求扩展**　如要原网址断网重开，再为在线版引入 [Service Worker](https://developer.mozilla.org/en-US/docs/Web/API/Service_Worker_API/Using_Service_Workers)，单独调整在线版的 Worker 来源策略，只缓存白名单中的版本化应用资源。验收首次安装、更新中断、多标签页、清缓存和回滚。保留可直接打开的单文件。Firefox、Safari、移动设备和更高资源上限均需独立验证。

### 复测入口

按[原型构建说明](../../tools/experiments/wasm/README.md)准备工具链和 SDK。以下命令在仓库根目录运行，后面三条需要本地私有基线，最后一条使用未占用的新目录。单文件复制、存储检查、前进后退和预览计时是本轮附加实验，尚未纳入这些脚本。

```powershell
npm test --prefix packages/sdk
py -B tools/experiments/wasm/build.py
py -B tools/experiments/wasm/smoke.py --samples
py -B tools/experiments/wasm/controls.py
py -B tools/experiments/wasm/verify.py --quick --samples 8 13 15 --rounds 3 --folder .local/runs/web-review
```
