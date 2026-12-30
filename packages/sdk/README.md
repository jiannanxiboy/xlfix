# @xlfix/sdk

[v0.2 客户端协议](../../docs/client-v02.md) · [规则与风险](../../docs/rules.md)

此 SDK 提供 v0.2 客户端协议的 TypeScript 接口。当前实现通过浏览器专用 Worker 处理本地 `File`，返回 `Blob`。

## 构建和接入

在仓库根目录用 Node 22 运行 `npm ci --prefix packages/sdk` 和 `npm test --prefix packages/sdk`。产物为 ES 模块和类型声明。按[离线构建说明](../../tools/experiments/wasm/README.md)编译 WASM。页面把 [worker.js](src/worker.js) 和 WASM 字节一起打包，示例见 [app.js](../../tools/experiments/wasm/app.js)。SDK 本身无运行时 npm 依赖。

```ts
import { capabilities, openSession } from "@xlfix/sdk";
import type { Plan } from "@xlfix/sdk";

async function repair(file: File, workerURL: string, encoded: string,
                      confirmPlan: (plan: Plan) => Promise<boolean>,
                      signal: AbortSignal) {
  const caps = capabilities();
  if (!caps.available || file.size > caps.inputBytes) throw Error("需要原生引擎");
  signal.throwIfAborted();
  const session = openSession({
    createWorker: () => new Worker(workerURL), // 客户端持有本地 Worker URL
    encoded, // xlfix_wasm.wasm 的 Base64
    onProgress: ({stage, completed, total}) => console.log(stage, completed, total)
  });
  const cancel = () => session.cancel();
  signal.addEventListener("abort", cancel, {once: true});
  try {
    const {rules} = await session.capabilities();
    const {data} = await session.analyze(file);
    const plan = await session.preview({scope: "repair", goals: ["recovery"]});
    if (!await confirmPlan(plan)) return;
    // confirmPlan 需要逐项展示有损操作，并在用户明确接受全部已选动作后返回 true。
    const confirmed = plan.actions.filter(a => a.requires_confirmation).map(a => a.id);
    const {blob, data: result} = await session.execute(plan, confirmed);
    return {blob, result, rules, format: data.report.format};
  } finally {
    signal.removeEventListener("abort", cancel);
    session.dispose();
  }
}
```

## 会话约定

- `groupActions(plan.actions, rules)` 按规则、范围、风险和确认要求生成展示分组。每组的 `actions` 引用原动作，`count` 是组内记录数，`actions.length` 是可独立选择的对象数。建议用动作 ID 过滤原计划，保持顺序。即使用户一次确认一组，也要提交对应的全部已选有损动作 ID。
- `analysis.display?.[action.object]` 可提供 `label`、`blank_range` 和 `formats_reset`。这些字段只用于展示，缺失时使用对象编号。名称可能重复，也可能含有私人信息，请在本机以纯文本显示，不要记录或上传。
- 顶层 `capabilities()` 用于浏览器环境初筛。连接后以 `await session.capabilities()` 返回的协议版本、引擎版本、规则目录和资源上限为准。当前支持 XLSX 和 BIFF8 XLS。输入上限 1 GiB，可变暂存页上限 192 MiB，WASM 线性内存上限 256 MiB，计划请求 JSON 上限 8 MiB。浏览器进程总内存还包含输入、下载 Blob 等。
- 128 MiB 以内沿用压缩快照。更大的文件在专用 Worker 内使用 `FileReaderSync` 按 1 MiB 读取，写前清空输入窗口，由核心重新核对指纹。大文件输出按块封装成 Blob，允许改写之前的块，输出字节数最多为输入大小加暂存预算。单部件压缩暂存仍受限，达到容量上限应提示用户改用原生版。参考[Web 交付与验证](../../clients/web/README.md)。
- `rules()` 从同一 WASM 实例读取 Rust 规则目录。一次完整 `analyze()` 返回诊断及两个默认计划。同一会话可反复 `preview()`，支持 `goals`、`include` 和 `dead_names`，选项与 CLI 对应。每次等待前一个调用完成。
- `execute(plan, confirmedActionIds)` 可接收同一输入的 v0.1 原生计划。未提供确认时不会自动同意任何有损动作。引擎逐项校验并重读文件复核 BLAKE3。确认有损动作后再调用。结果以 `data.applied` 和 `data.size_fallback` 为准。完成后 Worker 自动终止，调用方负责释放下载 URL。
- `cancel()` 终止 Worker 并以 `CANCELLED` 拒绝未完成的调用。`dispose()` 可重复调用。预览选项不合法时可在 `SELECTION` 后重试。遇到 `CONFIRMATION_REQUIRED` 可在确认或移除有损动作后使用同一会话重试。写出失败或取消后需要新会话。详见[错误与恢复](../../docs/client-v02.md#错误与恢复)。
- 使用默认 Excel 压缩核对 v0.1。打开 `experimentalFast` 会改变压缩字节和部分回退决定，仅供对照。

## Web 性能诊断

从 0.2.3 起，`openSession({createWorker, encoded, collectPerformance: true})` 可在本次 `analyze(file)` 返回的 `data.performance` 读取性能摘要。默认关闭。缺少对应导出的旧 WASM 或旧 Worker 仍返回原结果，调用方需允许该字段缺失。`report`、预览、执行和确认协议保持不变。

- `PerformanceProfile` 包含计算设置、外链目录计数和工作表摘要。仅供本地显示，可能包含工作表名称或部件路径，请勿写入日志。
- XLSX 的可选 `performance.storage` 按 ZIP 部件给出 `kind`、压缩字节数 `compressed` 和工作表编号 `sheet`。编号 0 表示工作簿级、共享或无法确认归属。图片可带从 1 开始的 `anchor: [列, 行]`，多次引用同一图片只记录一处。用原文件长度减去压缩字节总和得到 ZIP 结构等剩余开销。`performance.sheets[].bytes` 是工作表 XML 解压后的大小，仅用于原有诊断。
- 工作表的 `index` 从 1 开始，0 表示无法安全定位。`coverage` 为 `full`、`sampled`、`budget` 或 `partial`。有缺口时只能使用已知证据，不能外推总量或据此判定正常。工作表总数、引用跟踪上限及共享公式正文也影响可判定范围。
- [Web 判定模块](../../clients/web/src/verdict.js)与[项目模型](../../clients/web/src/performance.js)提供读取示例。诊断不参与动作生成和执行。该能力与用于处理日志的 `onTrace` 相互独立。

## Web 处理步骤

从 0.2.2 起，传入 `openSession({ createWorker, encoded, onTrace })` 可选用细分步骤。`onProgress` 和客户端 v0.2 协议保持原样。未传 `onTrace` 时，SDK 使用原请求格式，Worker 不启用引擎的额外消息。旧 Worker 只提供原有进度，调用方应能在缺少细分步骤时继续运行。

- `onTrace(event: TraceEvent)` 接收 `requestId`、`step`、`ordinal`、`completed`、`total` 和可选的 `stats`。请求号从 1 开始。`ordinal=0` 表示 Worker 步骤，正值是引擎内部匿名工作单元的序号，可能跳号。仅当请求号、步骤、序号和总量相同且总量大于零时，可比较两次计数。连续小部件会合并报告，长循环采样间隔至少 120 ms。切换步骤立即报告。
- SDK 通过 `trace: 1` 选择细节消息版本，忽略迟到的其他请求消息及未知版本的细节。处理日志的回调抛出异常不会中止会话。`EngineError.origin` 区分创建 Worker、消息收发、运行时、引擎及协议错误，启用细节时可带失败前的 `stats`。
- 回调只说明处理到达哪个位置。需要识别长等待时由主线程独立计时。内存和字节数等测量数据只适合本机计算，分享时应按区间或百分比转换。参见 [Web 日志实现](../../docs/task-logs.md)和[字段筛选](../../clients/web/src/logFormat.ts)。
