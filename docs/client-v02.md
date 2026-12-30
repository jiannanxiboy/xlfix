# xlfix 客户端协议 v0.2

[核心实现](../crates/xlfix-core/src/client.rs) · [TypeScript 类型](../packages/sdk/src/index.ts) · [SDK 示例](../packages/sdk/README.md) · [规则行为与限制](rules.md) · [回归步骤](../tools/experiments/wasm/README.md#复测)

## 入口与版本

协议字段 `protocol_version` 为字符串 `"0.2"`，`engine_version` 来自核心包版本，当前为 `"0.1.0"`。SDK 包版本为 `0.2.3`。对接时先读取能力声明。版本不同的客户端计划需重新生成。v0.1 的原生计划另有导入路径，仍需确认有损动作。

| 操作 | 原生 JSON 命令 | 浏览器 SDK |
|---|---|---|
| 查询版本、能力及规则 | `xlfix client capabilities` | `await session.capabilities()` 或 `await session.rules()` |
| 完整分析 | `xlfix client inspect INPUT` | `(await session.analyze(file)).data` |
| 自定义预览 | `xlfix client plan INPUT OPTIONS.json` | `await session.preview(options)` |
| 校验、执行与交付 | `xlfix client execute INPUT REQUEST.json OUTPUT` | `await session.execute(plan, confirmedActionIds)` |
| 放弃任务 | 原生进程无协作式取消 | `session.cancel()` 或 `session.dispose()` |

原生命令每次打开输入，成功时 stdout 仅有一个 JSON 对象，stderr 按行发送进度。失败时退出码非零，最后一行 stderr 为错误对象。需要复用分析时，Rust 使用 `xlfix::open_client` 获取会话。浏览器使用单个 Worker，先分析、再多次预览、最后执行一次。客户端收到执行结果后，再向用户提供新文件或 Blob。

旧 `diagnose`、`plan`、`repair`、`optimize`、`apply` 及旧 Rust 路径接口保留原有命令结构和信任边界。旧入口不会自动执行新协议的格式预检和有损操作确认。表中的入口提供 v0.2 校验。

## 从诊断到执行

`inspect` 返回版本、`report`、`repair`、`optimize` 和可选的 `display`。报告沿用 v0.1 字段，两个默认计划使用 v0.2 动作。

[Web SDK 性能诊断](../packages/sdk/README.md#web-性能诊断)按需在同次分析的顶层额外返回 `performance`。这是界面使用的本地摘要。缺失时照常使用原计划，不作性能结论。该字段不进入 `report`、动作标识、计划、确认集合或执行结果。原生客户端与未启用该选项的调用方保持原响应结构。

`display` 按动作的 `object` 索引，供本次会话内的预览和实际执行结果共用。可选的 `label` 为工作表名称或外部文件名。XLSX 通过工作簿关系和外链部件自身的关系 ID 定位，不访问外部目标。XLS 从 BoundSheet8 记录读取。空白样式的 `blank_range` 是包围范围，`formats_reset` 是恢复默认格式的单元格数。无标签、元数据不完整或读取超出展示预算时，客户端可使用对象编号。名称可能重复，不得用作选择键。展示信息不进入报告、动作 ID、提交计划或确认列表。

自定义预览请求示例

```json
{
  "protocol_version": "0.2",
  "options": {
    "scope": "optimize",
    "goals": ["startup", "size"],
    "include": ["unused-names"],
    "dead_names": "single"
  }
}
```

`goals` 的五个值为 `recovery`、`startup`、`style`、`runtime`、`size`。Web 和 Excel 界面分别显示 Recovery、Startup、Style、Runtime、Size。新请求只接受小写目标值。导入已保存的计划时，引擎会先转换策略和动作中的旧目标名，再校验计划。

SDK 只传 `options` 内的对象。目标默认全选，始终包含 `recovery`。`scope` 取 `repair` 或 `optimize`。可选项由规则目录提供，名称范围支持 `default`、`small`、`single`、`all`。不兼容的显式选择返回 `SELECTION`。

计划含版本、输入 `blake3`、`policy` 和 `actions`。客户端可删去整项动作。修改计数、对象、等级、确认要求或动作 ID 均会被拒绝。切换范围或目标时重新预览。

- 规则目录中的 `id` 对应动作的 `rule`。它还声明 `scope`、`goals`、`format`、`optional`、`granularity`、`risk` 和 `requires_confirmation`。
- 动作 `id` 为 `act_` 加 BLAKE3 十六进制摘要。输入指纹、规则、对象、计数和适用的名称范围参与计算。同一输入和动作在两个平台有相同 ID。它是选择键，不能充当授权凭证。
- `effect` 仅用于显示。v0.2 执行时从当前诊断重建动作，允许本地化展示，不信任客户端传回的文案。v0.1 导入仍逐项比对原计划的全部字段。
- `workbook`、`sheet`、`part` 表示整份工作簿、单张工作表、单个包部件。同一对象内聚合的多处命中按一个动作选择。

### 默认选择与风险提示

客户端通过动作的 `rule` 查找规则目录中的 `id`。`scope` 区分修复与优化。对当前预览中的动作，**初始勾选只取决于规则的 `optional` 属性**。`false` 表示默认勾选，`true` 表示初始不选。客户端为展示可选候选而传入的 `include` 不代表用户选择。缺少规则元数据时不自动勾选。

同一工作簿重新预览时，优先保留用户对相同动作 ID 的选择，包括主动取消的默认项。新 ID 按规则默认值初始化。换文件后清空选择。风险等级不改变分组或勾选状态。

| 风险 | 规则 ID | Web 客户端展示 |
|---|---|---|
| `low` | `copies`、`normal` | 展示改动 |
| `review` | `name-ref`、`formula`、`link-title`、`query-range`、`sst-runs`、`blank-styles`、`compact-links`、`normal-view` | 展示作用范围和影响 |
| `lossy` | `rebuild-biff`、`control`、`dead-names`、`unused-names` | 仅在规则旁显示警告图标，悬停、键盘聚焦或触屏点按可查看可能丢失的内容 |

当前目录中，`rebuild-biff` 和 `control` 属于默认修复，`dead-names` 和 `unused-names` 属于可选清理。四者都显示警告图标。完整目录见[规则总览](rules.md#规则总览)。

### 生成副本与执行校验

**用户点击“生成副本”即确认执行当前方案中所有已勾选的动作。** 网页版和 Excel 桌面版均无额外的风险确认弹窗。桌面版随后打开系统另存框。诊断、预览、勾选或查看提示本身均不提交执行请求。

1. 点击时按当前选择过滤预览计划的 `actions`，保持原有顺序和动作字段。取消勾选和已被目标筛掉的动作均不提交。
2. 从过滤后的动作中提取所有 `requires_confirmation === true` 的 ID，包含仍被选中的默认项和用户主动选中的可选项。每次提交重新计算，调用 `session.execute(plan, confirmedActionIds)`。没有需确认的动作时传空列表。
3. SDK 发送 `protocol_version`、`plan` 和 `confirmed_action_ids`。引擎逐项核对动作和确认列表。缺少确认返回 `CONFIRMATION_REQUIRED`，重复、过期或额外的确认 ID 均无效。预览被拒或缺少确认时，浏览器会话可继续使用。导入 v0.1 时先以相同策略预览，按所选动作核对确认 ID。

下面的 PowerShell 7 示例在遇到需确认动作时停止。输出路径必须不存在。

```powershell
$exe = ".\target\release\xlfix.exe"
$inputFile = "sample/workbook1.xlsx"
$analysis = & $exe client inspect $inputFile 2> scan.jsonl | ConvertFrom-Json
if ($LASTEXITCODE) { throw "请查看 scan.jsonl" }
$plan = $analysis.repair
if ($plan.actions.requires_confirmation -contains $true) { throw "需要用户确认有损动作" }
@{ protocol_version = "0.2"; plan = $plan; confirmed_action_ids = @() } |
    ConvertTo-Json -Depth 12 | Set-Content -Encoding utf8NoBOM request.json
& $exe client execute $inputFile request.json copy.xlsx 2> write.jsonl
```

## 进度与结果

事件包含版本、`stage`、`completed`、`total`、`unit`，等待同步时可带 `wait_ms`。同阶段常规进度最多每 80 ms 报告一次，阶段变化和完成事件立即发送。分析阶段依次为 `inspect`、`hash`、`analyze`、`ready`，执行阶段依次为 `validate`、`recheck`、`write`、原生 `sync`、`publish`、`done`。部分格式可跳过无关阶段。`preview` 用于预览错误。接收端只对有总量的阶段显示比例，单位为 `parts`、`bytes` 或 `files`。无可靠总量时三个计数字段为 null。浏览器附加 `stats` 用于开发测量。

Web SDK 可通过 [`onTrace`](../packages/sdk/README.md#web-处理步骤)额外订阅 Worker 与 WASM 的处理步骤，用于[处理日志](task-logs.md)。该扩展独立于协议进度。不同的检查可能重复进入 `inspect` 或 `analyze`，接收端按事件顺序显示，不能假定阶段只出现一次。

结果含实际计划 `applied`、`input_bytes`、`output_bytes` 和以下状态。空计划也会生成一份原样副本。失败或取消只产生错误，不能显示已发布。

| `status` | 含义 |
|---|---|
| `no_findings` | 完整诊断没有默认或可选命中，不能据此保证文件健康 |
| `not_executed` | 有命中，本次未选中可执行动作 |
| `applied` | 所选动作生效 |
| `partial` | 只执行了当前策略默认动作或所选可选规则的一部分 |
| `size_fallback` | 纯优化后文件增大，已还原输入并清空实际动作 |
| `repair_growth` | 存在修复动作且结果增大，保留修复 |

`partial`、`size_fallback`、`repair_growth`、`copied_original` 同时作为独立布尔值返回。部分执行且修复后增大时，主状态为 `repair_growth`，`partial` 仍为 true。浏览器下载内容在 `result.blob`，协议结果在 `result.data`。

## 错误与恢复

错误含版本、`code`、`stage` 和 `recovery`。SDK 抛出 `EngineError`，引擎尚未初始化时 `engine_version` 可为 null。客户端依据代码本地化提示，避免展示路径或原始解析错误。

| 错误码 | 恢复建议 |
|---|---|
| `PROTOCOL` | `upgrade`，核对 SDK 与引擎版本 |
| `INVALID_REQUEST`、`SELECTION` | `revise_options`，检查请求结构、范围、格式和目标 |
| `INVALID_PLAN`、`DUPLICATE_ACTION` | `replan`，重新生成计划 |
| `CONFIRMATION_REQUIRED` | `confirm`，返回方案核对选择，由用户再次点击“生成副本”后按当前动作重新提交 |
| `INPUT_CHANGED`、`READ` | `reanalyze`，重新读取原件 |
| `FORMAT_MISMATCH`、`UNSUPPORTED_FORMAT`、`UNSUPPORTED_BIFF`、`CORRUPT` | `choose_file`，核实格式和原件 |
| `MACRO_ENABLED`、`BINARY_WORKBOOK`、`SIGNED`、`ENCRYPTED` | `choose_file`，选择受支持的副本 |
| `TOO_LARGE`、`ZIP_LIMIT` | `reduce_file`，核对输入、请求或解压限制 |
| `OUTPUT_EXISTS`、`WRITE`、`PUBLISH` | `choose_destination`，选择新的可写位置 |
| `CAPACITY` | `use_native`，浏览器暂存不足 |
| `INVALID_STATE`、`CANCELLED`、`DISPOSED`、`BUSY`、`RUNTIME` | `restart`，等待当前操作或创建新会话 |

## 格式和资源边界

引擎根据容器、内容类型、包关系、工作簿 XML、BIFF8 文件头和已知识别标记判断格式，再核对扩展名。仅处理已验证的 XLSX 和 OLE/BIFF8 XLS。拒绝识别到的 XLSM、XLSB、加密、签名和其他不支持的输入。不验证签名真实性，不提供解密。现阶段仍只建议处理可信文件。

- 以 `capabilities.limits` 为准。原生入口和[Web 客户端](../clients/web/README.md)的输入上限均为 1 GiB。Web 超过 128 MiB 的输入采用窗口读取和分块 Blob 输出。可变暂存页上限 192 MiB，WASM 线性内存上限 256 MiB。浏览器总占用还包括输入、Blob 和运行时。两个入口的单次请求 JSON 上限均为 8 MiB。
- ZIP 目录上限 8 MiB、4096 个部件。单个部件最多 1 GiB，总解压量最多 2 GiB。超过 1 MiB 的部件压缩比不超过 256 倍。逐部件流式核对实际长度和 CRC，故预检会增加读取成本。v0.2 输入不接受 ZIP64 中央目录，旧原生引擎保留原 ZIP64 能力。
- 内容类型和根关系文件分别最多 2 MiB。常规 XML 和关系文件最多 16 MiB，工作簿深度上限 256 层。工作表、外链、计算链、样式和共享字符串使用单独的流式或分块路径，仍受部件和总量上限约束。
- 原生输出在同目录暂存并同步，发布时拒绝覆盖。浏览器仅向当前 Worker 提供内存句柄，终止 Worker 可取消处理。宿主负责释放下载 URL。协议不会代替用户作出风险确认。

## 兼容性验收

[公开 Rust 测试](../tests/client_protocol.rs)覆盖格式、限额、身份、风险、空计划、部分执行和写出失败。[浏览器测试](../tools/experiments/wasm/smoke.py)比对两个平台的声明、诊断、计划、错误和结果。[Web 客户端测试](../clients/web/test_web.py)对照实际规则目录检查默认勾选与图标，并核对生成副本时提交的确认 ID。[私有回放](../tools/check_baseline.py)核实旧 CLI 和新入口对 v0.1 的兼容性。默认使用 Excel 压缩参数，实验性快速压缩单独验证。

### 本轮验收结果

2026-12-22 使用 Windows x64、Chromium 148.0.7778.96 和私有冻结包验证。仅记录汇总，原件、计划详情和下载副本留在本机。

| 用例 | 结果 |
|---|---|
| 15 份完整诊断，含 13 份 XLSX 和 2 份 BIFF8 XLS | 统一目标名后，原生端、浏览器端与 v0.1 一致 |
| 30 组默认计划 | 旧 CLI 直接执行和重放、新原生入口重放、浏览器下载与冻结输出逐字节相同 |
| 15 组自定义计划 | 两平台动作 ID、实际结果及输出一致，缺少确认时拒绝执行 |
| 6 类异常输入 | 两平台错误码、阶段和恢复建议一致 |
| 13 组快速压缩对照 | 样本 11 触发预期的体积回退，该模式不承诺字节一致 |
| 离线及模拟 HTTPS 页面 | 离线请求为零，模拟源加载 HTML 后无新增网络请求 |

默认压缩 30 次浏览器运行中，观测到的 WASM 线性内存最大值为 71.81 MiB，暂存页峰值最大为 15.12 MiB。以上数值仅代表本轮样本。仓库的[原生基准](samples.md#最新引擎实测)测量兼容命令 `optimize`，不含 v0.2 格式和完整性预检。
