import { nextTick } from "vue"
import { EngineError, PROTOCOL_VERSION } from "@xlfix/sdk"
import type { Analysis, Execution, Failure, Options, Plan, TraceEvent } from "@xlfix/sdk"
import type { ClientHost, DesktopEvents, Events, InputError, JobProgress, NativeFile } from "../host"

type Action =
  | { op: "analyze" }
  | { op: "preview"; options: Options }
  | { op: "execute"; singles: boolean; selected: string[]; confirmed: string[] }
type Command =
  | { op: "ready"; bridge: 1; protocol: typeof PROTOCOL_VERSION }
  | { op: "pick" | "painted" | "reveal" | "home" }
  | { op: "cancel" | "release" | "review"; ticket: number }
  | (Action & { ticket: number; request: number })

type Response =
  | { kind: "progress"; data: JobProgress }
  | { kind: "trace"; data: Omit<TraceEvent, "requestId"> }
  | { kind: "failure"; error: Failure; picker?: boolean }
  | { kind: "ok"; data: unknown }
type Incoming =
  | { kind: "selected"; file: NativeFile }
  | { kind: "rejected"; code: InputError }
  | { kind: "help" | "reveal_failed" | "present" }
  | { kind: "theme"; dark: boolean }
  | (Response & { ticket: number; request: number })
interface WebView {
  postMessage(message: Command): void
  postMessageWithAdditionalObjects(message: { op: "drop" }, objects: File[]): void
  addEventListener(name: "message", listener: (msg: MessageEvent<Incoming>) => void): void
  removeEventListener(name: "message", listener: (msg: MessageEvent<Incoming>) => void): void
}

// This module only belongs to the desktop entry. The offline website cannot
// switch to native mode via a query parameter or a global named "chrome".
declare global {
  interface Window { chrome: { webview: WebView } }
}
const bridge = window.chrome.webview
let ui: DesktopEvents | undefined
let current: NativeSession | undefined
let handoff: Promise<void> = Promise.resolve()
let startPaint: (() => void) | undefined

function receive({data}: MessageEvent<Incoming>) {
  switch (data.kind) {
    case "present": startPaint?.(); break
    case "selected": ui?.selected(data.file); break
    case "rejected": ui?.rejected(data.code); break
    case "theme": ui?.theme(data.dark); break
    case "help": ui?.help(); break
    case "reveal_failed": ui?.revealFailed(); break
    default: current?.receive(data)
  }
}

function afterPaint(fn: () => void) {
  void nextTick(() => requestAnimationFrame(() => requestAnimationFrame(fn)))
}

class NativeSession {
  private pending?: { accept(value: unknown): void; reject(reason: unknown): void }
  // Request 1 is the catalog delivered with the native ticket.
  private request = 1
  constructor(readonly file: NativeFile, private readonly events: Events) {}
  private call<T>(action: Action) {
    if (current !== this || this.pending) return Promise.reject(new EngineError("INVALID_STATE"))
    return new Promise<T>((resolve, reject) => {
      this.pending = { accept: data => resolve(data as T), reject }
      try {
        bridge.postMessage({ ...action, ticket: this.file.ticket, request: ++this.request })
      } catch {
        this.pending = undefined
        reject(new EngineError("RUNTIME"))
      }
    })
  }
  receive(reply: Response & {ticket: number; request: number}) {
    const pending = this.pending
    if (!pending || this.request !== reply.request || reply.ticket !== this.file.ticket) return
    if (reply.kind === "progress") return this.events.onProgress(reply.data)
    if (reply.kind === "trace") return this.events.onTrace({ ...reply.data, requestId: reply.request })
    this.pending = undefined
    if (reply.kind === "failure") {
      const {code,stage,recovery,engine_version} = reply.error
      pending.reject(new EngineError(code,stage,recovery,engine_version,reply.picker ? "client" : "engine"))
    } else pending.accept(reply.data)
  }
  async capabilities() { return this.file.catalog }
  async analyze() { return { data: await this.call<Analysis>({ op: "analyze" }) } }
  preview(options: Options) { return this.call<Plan>({ op: "preview", options }) }
  execute(plan: Plan, confirmed: string[]) {
    // The engine retains the actual issued plans. Only transmit the active
    // choice of plan and IDs. The destination always comes from a native picker.
    return this.call<{ data: Execution; saved: string } | null>({
      op: "execute", singles: plan.policy.dead_names === "single",
      selected: plan.actions.map(a => a.id), confirmed
    })
  }
  cancel() { bridge.postMessage({ op: "cancel", ticket: this.file.ticket }) }
  dispose() {
    if (current !== this) return
    current = undefined
    this.pending?.reject(new EngineError("DISPOSED"))
    this.pending = undefined
    bridge.postMessage({ op: "release", ticket: this.file.ticket })
  }
}

export const excel: ClientHost = {
  available: !!bridge,
  inputBytes: 1 << 30,
  open(file, events) {
    if (!("ticket" in file)) throw new EngineError("INVALID_REQUEST")
    current = new NativeSession(file, events)
    return current
  },
  desktop: {
    mount(events) {
      ui = events
      bridge.addEventListener("message", receive)
      // Prepare the shared task view under the native picker. Delay the
      // handoff until the host confirms that it can be shown.
      let timer: number | undefined
      let observer: PerformanceObserver | undefined
      handoff = new Promise<void>(resolve => {
        startPaint = () => {
          startPaint = undefined
          events.present()
          let finished = false
          function finish() {
            if (finished) return
            finished = true
            window.clearTimeout(timer)
            observer?.disconnect()
            afterPaint(() => {
              bridge.postMessage({ op: "painted" })
              resolve()
            })
          }
          observer = new PerformanceObserver(entries => {
            if (entries.getEntriesByName("first-contentful-paint").length) finish()
          })
          observer.observe({ type: "paint", buffered: true })
          timer = window.setTimeout(finish, 3000)
        }
      })
      bridge.postMessage({ op: "ready", bridge: 1, protocol: PROTOCOL_VERSION })
      return () => {
        startPaint = undefined
        observer?.disconnect()
        window.clearTimeout(timer)
        bridge.removeEventListener("message", receive)
        ui = undefined
      }
    },
    pick() { bridge.postMessage({ op: "pick" }) },
    drop(file) {
      try { bridge.postMessageWithAdditionalObjects({ op: "drop" }, [file]) }
      catch { ui?.rejected("READ") }
    },
    home() { bridge.postMessage({ op: "home" }) },
    reveal() { bridge.postMessage({ op: "reveal" }) },
    reviewReady() {
      const active = current
      afterPaint(() => void handoff.then(() => {
        if (active && active === current)
          bridge.postMessage({ op: "review", ticket: active.file.ticket })
      }))
    }
  }
}
