import { EngineError, PROTOCOL_VERSION } from "@xlfix/sdk"
import type { Action, Execution, Stats, TraceStep } from "@xlfix/sdk"
import { knownRule } from "./presentation"
import { errors, stages } from "./text"
import { build } from "./host"

export const stepNames = {
  ...stages,
  worker_received: "后台任务已接收请求", wasm_init: "正在初始化本机引擎", catalog: "正在读取引擎能力",
  read_source: "正在读取原件", reread_source: "正在重新读取原件", prepare_window: "正在准备分块读取",
  reset_window: "正在重置读取窗口", encode_request: "正在编码处理方案", execute: "正在提交处理方案",
  make_blob: "正在封装下载文件", reply_analysis: "正在返回诊断结果", reply_plan: "正在返回处理方案",
  reply_result: "正在返回副本", format: "正在识别文件格式", zip_directory: "正在检查 ZIP 目录",
  zip_crc: "正在校验 ZIP 部件完整性", zip_metadata: "正在验证工作簿结构", biff_container: "正在检查 XLS 容器",
  workbook: "正在读取工作簿定义", styles: "正在分析样式", blank_scan: "正在扫描空白格式",
  blank_refs: "正在核对空白区域引用", blank_plan: "正在计算空白格式清理范围", link_titles: "正在检查外链表名",
  references: "正在扫描引用关系", open_scan: "正在检查工作表结构", open_xml: "正在核实工作表异常",
  names: "正在分析名称依赖", link_cache: "正在检查外链缓存", biff: "正在解析 XLS 记录",
  strings: "正在检查共享字符串", display: "正在整理显示信息", plans: "正在生成处理方案",
  copy: "正在复制原始数据", rewrite: "正在改写工作簿部件", blank_write: "正在改写空白格式",
  link_write: "正在改写外链", styles_write: "正在改写样式", workbook_write: "正在改写工作簿定义",
  compress: "正在压缩副本", append: "正在写入压缩部件", seal: "正在封装 ZIP 目录",
  biff_rebuild: "正在重建 XLS 工作簿", sort: "正在排序 XLS 数据", sheet_write: "正在写入工作表",
  patch: "正在修复文本格式", views: "正在更新工作表视图", size_fallback: "正在恢复原始内容",
  create_worker: "正在启动后台任务", capabilities: "正在连接本机引擎", analyze_request: "正在请求诊断",
  preview_single: "正在准备单字符名称方案", create_url: "正在准备下载链接",
  unknown: "正在处理工作簿"
} satisfies Record<TraceStep | keyof typeof stages | "create_worker" | "capabilities" | "analyze_request" |
  "preview_single" | "create_url" | "unknown", string>
export type Step = keyof typeof stepNames

const MiB = 1 << 20
const encoder = new TextEncoder()
const maxBytes = 16 * 1024
export const historyLimit = 200

export function valid(n: unknown): n is number {
  return typeof n === "number" && Number.isSafeInteger(n) && n >= 0 && n <= 2 ** 40
}

function member(value: unknown, allowed: readonly string[]) {
  return typeof value === "string" && allowed.includes(value) ? value : "unknown"
}

export function stageName(value: unknown) {
  return typeof value === "string" && Object.hasOwn(stages, value) ? value as keyof typeof stages : "unknown"
}

export function band(n: unknown, limits = [1, 10, 50, 100, 500, 1000, 5000]) {
  if (!valid(n)) return "unknown"
  if (!n) return "0"
  const i = limits.findIndex(limit => n <= limit)
  return i < 0 ? limits.at(-1) + "+" : (limits[i - 1] ?? 0) + "-" + limits[i]
}

function sizeBand(bytes: number) {
  return valid(bytes) ? band(Math.ceil(bytes / MiB), [1, 8, 32, 64, 128, 256, 512, 1024, 2048]) : "unknown"
}

// These helpers construct new, bounded strings only. Never spread a protocol
// object into the log. Diagnostics, actions and exceptions can all contain private text.
export function header(format: "xls" | "xlsx", bytes: number) {
  const id = crypto.getRandomValues(new Uint32Array(1))[0]!.toString(16).padStart(8, "0")
  const ua = navigator.userAgent
  const browser = /Edg\/(\d{1,3})\./.exec(ua)?.[1]
  const chrome = /Chrome\/(\d{1,3})\./.exec(ua)?.[1]
  const family = browser ? "Edge/" + browser : chrome ? "Chrome/" + chrome : "other"
  const os = /Windows/.test(ua) ? "Windows" : /Android/.test(ua) ? "Android" :
    /Macintosh/.test(ua) ? "macOS" : /Linux/.test(ua) ? "Linux" : "other"
  const host = build.excel ? "excel_webview2 excel=" + build.excel
    : location.protocol === "file:" ? "web_offline" : "web_static"
  return [
    `log=1 task=${id} web=${build.version} sdk=${build.sdk} build=${build.id} bundled_engine=${build.engine} protocol=${PROTOCOL_VERSION}`,
    `host=${host} browser=${family} os=${os} format=${format} size_mib=${sizeBand(bytes)}`
  ]
}

export function engineVersion(v: unknown) {
  return typeof v === "string" && /^\d{1,4}\.\d{1,4}\.\d{1,4}$/.test(v) ? v : "unknown"
}

export function memory(s?: Stats) {
  if (!s || !valid(s.wasmBytes) || !valid(s.stagingPeak)) return ""
  return `wasm_mib=${Math.ceil(s.wasmBytes / MiB)} staging_peak_mib=${Math.ceil(s.stagingPeak / MiB)}`
    + (valid(s.ms) ? " worker_ms=" + s.ms : "")
}

export function failureInfo(e: unknown) {
  if (!(e instanceof EngineError))
    return { code: "unknown", info: "origin=client code=unknown", message: "本机处理未完成。", stats: "" }
  const code = typeof e.code === "string" && Object.hasOwn(errors, e.code) ? e.code : "unknown"
  const origin = member(e.origin, ["client", "create_worker", "post_message", "worker_error", "message_error",
    "worker", "engine", "protocol"])
  const recovery = member(e.recovery, ["upgrade", "restart", "revise_options", "replan", "reanalyze", "confirm",
    "choose_file", "use_native", "choose_destination", "reduce_file"])
  const message = code === "unknown" ? "本机处理未完成。" : errors[code]
  return { code, message, stats: memory(e.stats),
    info: `origin=${origin} code=${code} stage=${stageName(e.stage)} recovery=${recovery}` }
}

export function ruleCounts(actions: readonly Action[]) {
  const counts = new Map<string, number>()
  for (const action of actions) {
    const rule = knownRule(action.rule) ? action.rule : "unknown"
    counts.set(rule, (counts.get(rule) ?? 0) + 1)
  }
  return [...counts].map(([rule, count]) => rule + ":" + count).join(",") || "none"
}

export function outcomeInfo(result: Execution) {
  const status = member(result.status, ["no_findings", "not_executed", "applied", "partial", "size_fallback", "repair_growth"])
  return `status=${status} applied=${ruleCounts(result.applied.actions)} output_mib=${sizeBand(result.output_bytes)}`
    + ` copied=${+!!result.copied_original} fallback=${+!!result.size_fallback} partial=${+!!result.partial} growth=${+!!result.repair_growth}`
}

// Samples go first, then ordinary steps, then old boundaries. Protected
// records (initial context, first failure) and the most recent rows survive.
export type Entry = { seq: number; ms: number; label: string; line: string; priority: number }
export function evict(entries: Entry[]) {
  for (let priority = 0; priority <= 2; priority++) {
    const index = entries.findIndex((row, i) => row.priority === priority && i < entries.length - 3)
    if (index >= 0) return entries.splice(index, 1)[0]!
  }
  return entries.splice(1, 1)[0]!
}
export function timestamp(ms: number) { return "+" + (ms / 1000).toFixed(3) }
export function boundedText(header: string[], entries: readonly Entry[], footer: string, dropped: number) {
  const lines = [...entries]
  const bytes = (s: string) => encoder.encode(s).length
  const prefix = header.join("\n") + "\n"
  let length = bytes(prefix) + bytes(footer) + 24 // reserve the omitted count
  for (const row of lines) length += bytes(row.line) + 1
  while (length > maxBytes && lines.length > 3) {
    length -= bytes(evict(lines).line) + 1
    dropped++
  }
  return prefix + lines.map(row => row.line + "\n").join("") + footer + " dropped=" + dropped
}
