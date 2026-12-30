import type { Action, Execution, Stats, TraceEvent } from "@xlfix/sdk"
import { build, type JobProgress } from "./host"
import { band, boundedText, engineVersion, evict, failureInfo, header, historyLimit, memory, outcomeInfo,
  ruleCounts, stageName, stepNames, timestamp, valid } from "./logFormat"
import type { Entry, Step } from "./logFormat"

type Operation = "capabilities" | "analyze" | "preview" | "preview_single" | "execute"
type State = "running" | "review" | "failed" | "cancelled" | "done"
type Wait = "no_message" | "no_progress" | "long_step"
const quietMs = 30_000
const longStepMs = 60_000
const clock = () => Math.round(performance.now())
const seconds = (ms: number) => Math.floor(ms / 1000)
const titles: Record<Operation, string> = {
  capabilities: "准备本机引擎", analyze: "诊断工作簿", preview: "准备处理方案",
  preview_single: "准备单字符名称方案", execute: "生成副本"
}
const waitText: Record<Wait, string> = {
  no_message: "未收到进度更新", no_progress: "没有新的进展", long_step: "这一步用时较长"
}
export interface Snapshot { text: string; ms: number }

// One main-thread log per accepted file. It owns no File, plan, display name,
// exception, Worker, URL or session. All mutations are synchronous.
export class TaskLog {
  private readonly start = clock()
  private readonly context: string[]
  private now = this.start
  private phaseStart = this.start
  private opStart = this.start
  private opEnd?: number
  private lastMessage = this.start
  private lastAdvance = this.start
  private stepStart = this.start
  private observationStart = this.start
  private lastTick = this.start
  private paused = document.hidden
  private lastSample = this.start
  private waitStart = this.start
  private firstError = false
  private dropped = 0
  private seq = 0
  private request = 0
  private attempt = 0
  private engine = "unconfirmed"
  private io = build.excel ? "native" : "unknown"
  private parts = "unknown"
  private sheets = "unknown"
  private stats = ""
  private stage = "unknown"
  private stageCount = 0
  private stageTotal = 0
  private ordinal = 0
  private count = 0
  private total = 0
  private detailed = false
  private selected = ""
  private result = ""
  private error = ""
  private op: Operation = "capabilities"
  state: State = "running"
  step: Step = "create_worker"
  wait?: Wait
  resumed = false
  warned = false
  entries: Entry[] = []

  constructor(format: "xls" | "xlsx", bytes: number) {
    this.context = header(format, bytes)
    this.append("job.accept", "已选择工作簿", 3)
    this.append(build.excel ? "native.start" : "worker.create", stepNames.create_worker, 2)
  }

  private append(event: string, label: string, priority = 1) {
    const ms = this.now - this.start
    const line = `${timestamp(ms)} r=${this.request} ${event}`
    const entries = [...this.entries, { seq: ++this.seq, ms, line, label, priority }]
    if (entries.length > historyLimit) {
      evict(entries)
      this.dropped++
    }
    this.entries = entries
  }

  get elapsed() { return seconds(this.now - this.phaseStart) }
  get current() { return stepNames[this.step] }
  get percent() {
    // A member's byte counter may restart many times. Only display a
    // percentage for the whole stage, never a mixture of those counters.
    if (this.step === "zip_crc" && this.stage === "inspect" && this.stageTotal)
      return Math.floor(100 * this.stageCount / this.stageTotal)
    if (this.total && ["read_source", "reread_source", "hash", "recheck"].includes(this.step))
      return Math.floor(100 * this.count / this.total)
    return null
  }
  get delay() {
    if (!this.wait) return ""
    if (this.wait === "long_step") return waitText.long_step
    const since = this.wait === "no_message" ? this.lastMessage : this.lastAdvance
    return `已有 ${seconds(this.now - Math.max(since, this.observationStart))} 秒${waitText[this.wait]}`
  }
  get summary() {
    if (this.state === "done") return "副本已就绪"
    if (this.state === "review" && !this.error) return "诊断完成，处理方案已就绪"
    if (this.state === "cancelled") return "已取消处理。最后一步是" + this.current.replace(/^正在/, "")
    if (this.error) return this.error
    return this.current + (this.wait ? "，" + this.delay : "")
  }
  get failed() { return !!this.error }

  begin(op: Operation, selected?: readonly Action[], confirmed = 0, singles = false) {
    this.now = this.lastTick = this.opStart = this.observationStart = this.lastMessage = this.lastAdvance =
      this.stepStart = this.lastSample = clock()
    this.paused = document.hidden
    this.state = "running"
    this.op = op
    this.request++
    this.opEnd = undefined
    this.stats = ""
    this.stage = op === "preview" || op === "preview_single" ? "preview" : "unknown"
    this.stageCount = this.stageTotal = 0
    this.error = ""
    this.detailed = false
    this.ordinal = this.total = this.count = 0
    this.step = op === "analyze" ? "analyze_request" : op
    if (op === "execute") {
      this.attempt++
      this.phaseStart = this.now
      this.warned = false
      this.selected = `rules=${ruleCounts(selected ?? [])} confirmed=${confirmed} singles=${singles ? "on" : "off"}`
    }
    this.append(op + ".begin" + (op === "execute" ? ` attempt=${this.attempt} ${this.selected}` : ""),
      "开始" + titles[op], 2)
  }

  private advance() {
    this.lastAdvance = this.now
    if (this.wait) this.endWait("resumed", "处理进度已恢复")
  }

  private observe(step: Step, ordinal: number, count: unknown, total: unknown) {
    const changed = step !== this.step || ordinal !== this.ordinal
    const comparable = valid(count) && valid(total) && total > 0 && count <= total
    const advanced = changed || (comparable && (this.total !== total || count > this.count))
    if (advanced) this.advance()
    if (changed) {
      this.step = step
      this.ordinal = ordinal
      this.stepStart = this.now
      this.count = this.total = 0
    }
    if (comparable && advanced) {
      this.count = count
      this.total = total
    }
    if (changed || this.now - this.lastSample >= 2000) {
      this.lastSample = this.now
      const unit = ordinal ? " unit_no=" + ordinal : ""
      const pct = this.total ? " pct=" + Math.floor(100 * this.count / this.total) : ""
      const label = changed && !["worker_received", "encode_request", "reply_analysis", "reply_plan", "reply_result"].includes(step)
        ? this.current.replace(/^正在/, "") : ""
      this.append(`step=${step}${unit}${pct} ${this.stats}`.trimEnd(), label, changed ? 1 : 0)
    }
    this.checkWait()
  }

  trace(event: TraceEvent) {
    if (this.state !== "running" || event.requestId !== this.request || !valid(event.ordinal)) return
    if (typeof event.step !== "string" || !Object.hasOwn(stepNames, event.step)) return
    this.lastMessage = this.now = clock()
    this.stats = memory(event.stats) || this.stats
    if (event.step === "prepare_window" || event.step === "reset_window") this.io = "windowed"
    if (event.step === "read_source" || event.step === "reread_source") this.io = "snapshot"
    if (event.ordinal) this.detailed = true
    this.observe(event.step, event.ordinal, event.completed, event.total)
  }

  progress(p: JobProgress) {
    if (this.state !== "running") return
    this.lastMessage = this.now = clock()
    this.stats = memory(p.stats) || this.stats
    const stage = stageName(p.stage)
    if (stage === "inspect" && p.unit === "parts" && this.parts === "unknown") this.parts = band(p.total)
    if (stage !== this.stage) {
      this.stage = stage
      this.stageCount = this.stageTotal = 0
      this.advance()
      this.append("stage=" + stage, "", 1)
    }
    if (valid(p.completed) && valid(p.total) && p.total > 0 && p.completed <= p.total &&
        (this.stageTotal !== p.total || this.stageCount < p.completed)) {
      this.stageTotal = p.total
      this.stageCount = p.completed
      this.advance()
    }
    // Do not compare ZIP part totals with byte counters for individual parts.
    if (!this.detailed) this.observe(stage, 0, p.completed, p.total)
    else if (stage === this.step && (stage === "hash" || stage === "recheck"))
      this.observe(this.step, this.ordinal, p.completed, p.total)
    else this.checkWait()
  }

  private endWait(reason: string, label: string) {
    this.append(`wait.end reason=${reason} kind=${this.wait} duration_ms=${this.now - this.waitStart}`, label, 2)
    this.resumed = reason === "resumed"
    this.wait = undefined
  }

  private checkWait() {
    if (this.paused || this.state !== "running") return
    const elapsed = (from: number) => this.now - Math.max(from, this.observationStart)
    const comparable = this.total || (this.stage === "inspect" &&
      (this.step === "zip_crc" || this.step === "references") && this.stageTotal)
    const kind = elapsed(this.lastMessage) >= quietMs ? "no_message" :
      comparable && elapsed(this.lastAdvance) >= quietMs ? "no_progress" :
      !comparable && elapsed(this.stepStart) >= longStepMs ? "long_step" : undefined
    if (kind === this.wait) return
    if (!kind) {
      this.endWait("message", "已收到消息，进展暂时未知")
      return
    }
    if (!this.wait) {
      this.waitStart = this.now
      this.resumed = false
      this.append(`wait.begin reason=${kind} step=${this.step} unit_no=${this.ordinal}`
        + ` quiet_ms=${elapsed(this.lastMessage)} no_advance_ms=${elapsed(this.lastAdvance)}`, waitText[kind], 2)
    } else this.append("wait.change reason=" + kind, "")
    this.wait = kind
    this.warned = true
  }

  tick(hidden = document.hidden) {
    if (this.state !== "running") return
    this.now = clock()
    const jump = this.now - this.lastTick > 5000
    this.lastTick = this.now
    if (hidden !== this.paused || (jump && !hidden)) {
      this.paused = hidden
      this.observationStart = this.now
      if (this.wait) this.endWait("interrupted", "等待观察已中断")
      const kind = hidden ? "hidden" : jump ? "clock_gap" : "visible"
      this.append("observation." + kind, hidden ? "页面转入后台" : "重新观察处理进度")
    }
    this.checkWait()
  }

  received(stats?: Stats, version?: string, sheets?: number) {
    if (this.state !== "running") return
    this.opEnd = this.lastMessage = this.lastAdvance = this.now = clock()
    if (this.wait) this.endWait("resumed", "已收到处理结果")
    if (version !== undefined) this.engine = engineVersion(version)
    if (sheets !== undefined) this.sheets = band(sheets)
    this.stats = memory(stats) || this.stats
    this.append(`${this.op}.ok ms=${this.now - this.opStart} ${this.stats}`.trimEnd(), titles[this.op] + "完成", 2)
    if (this.op === "execute" && !build.excel) {
      this.step = "create_url"
      this.stepStart = this.now
      this.ordinal = this.total = this.count = 0
      this.append("download.prepare", this.current, 2)
    }
  }

  review() {
    this.state = "review"
    this.now = clock()
    this.append("review.ready", "处理方案已就绪", 2)
  }

  saveDismissed() {
    this.now = clock()
    if (this.wait) this.endWait("interrupted", "已关闭另存窗口")
    this.state = "review"
    this.append("save.dismiss", "未选择保存位置，保留当前勾选", 2)
  }

  finish(result: Execution) {
    this.state = "done"
    this.now = clock()
    this.result = outcomeInfo(result)
    this.append((build.excel ? "save.complete " : "download.ready ") + this.result,
      build.excel ? "副本已保存" : "副本已就绪", 2)
  }

  fail(e: unknown, retry = false) {
    this.now = clock()
    if (this.wait) this.endWait("failed", "处理未完成")
    this.state = retry ? "review" : "failed"
    const { code, message, info, stats } = failureInfo(e)
    this.stats = stats || this.stats
    this.error = message
    this.append(`${this.op}.error ${info} last_step=${this.step} retry=${+retry} ${this.stats}`.trimEnd(),
      titles[this.op] + "未完成 · " + code, this.firstError ? 2 : 3)
    this.firstError = true
  }

  cancel() {
    this.now = clock()
    if (this.wait) this.endWait("cancelled", "停止等待")
    this.state = "cancelled"
    this.append("cancelled source=user", "已取消处理", 2)
  }

  download() {
    if (this.state !== "done") return
    this.now = clock()
    this.append("download.requested", "已发起下载")
  }

  snapshot(): Snapshot {
    const at = this.state === "running" ? clock() : this.now
    const ms = at - this.start
    const progress = this.total ? " pct=" + Math.floor(100 * this.count / this.total) : ""
    const end = this.opEnd ?? at
    const head = [
      "xlfix · " + this.summary, ...this.context,
      `engine=${this.engine} io=${this.io} parts=${this.parts} sheets=${this.sheets}`,
      `state=${this.state} op=${this.op} request=${this.request} attempt=${this.attempt} op_ms=${end - this.opStart}`,
      `last_stage=${this.stage} step=${this.step} unit_no=${this.ordinal}${progress} step_ms=${end - this.stepStart}`,
      `last_msg_ms_ago=${end - this.lastMessage} last_advance_ms_ago=${end - this.lastAdvance} wait=${this.wait ?? "none"}`,
      this.stats, this.selected, this.result
    ].filter(Boolean)
    return { ms, text: boundedText(head, this.entries, timestamp(ms) + " snapshot state=" + this.state, this.dropped) }
  }
}
