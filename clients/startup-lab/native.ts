// Read-only host adapter. No JS-facing API accepts a file name or a path.
import { computed, nextTick, onMounted, ref, shallowRef } from "vue"
import type { Action, Analysis, Capabilities, Plan, Progress } from "@xlfix/sdk"
import { errors } from "@/text"

type View = {
  catalog: Capabilities, data: Analysis, regular: Plan, extended?: Plan
}
type Reply =
  | { type: "begin", name: string, bytes: number }
  | { type: "progress", value: Progress }
  | { type: "report", view: View }
  | { type: "error", code: keyof typeof errors }
  | { type: "reset" }
type Message = "open" | "cancel" | "loaded" | "painted" | "review"
declare global {
  interface Window {
    chrome: { webview: {
      postMessage(cmd: Message): void
      addEventListener(type: "message", fn: (e: MessageEvent<Reply>) => void): void
    } }
  }
}
export const maxSize = "1 GiB"

export function useJob() {
  const host = window.chrome.webview
  const name = ref(""), bytes = ref(0), message = ref("")
  const phase = ref<"idle" | "analyzing" | "review" | "error">("idle")
  const busy = computed(() => phase.value === "analyzing")
  const progress = shallowRef<Progress>()
  const view = shallowRef<View>()
  const analysis = computed(() => view.value?.data)
  const catalog = computed(() => view.value?.catalog)
  const display = computed(() => view.value?.data.display ?? {})
  const singles = ref(false)
  const plan = computed(() => singles.value ? view.value?.extended : view.value?.regular)
  const actions = computed(() => plan.value?.actions ?? [])
  const selected = shallowRef(new Set<string>())
  const nameOptions = computed(() => {
    const expanded = view.value?.extended?.actions.find(a => a.rule === "dead-names")
    if (expanded) return { singles: singles.value, expanded,
      regular: view.value?.regular.actions.find(a => a.rule === "dead-names") }
  })
  function select(items: Action[], choice: boolean | Set<string>, includeSingles?: boolean) {
    if (includeSingles !== undefined && view.value?.extended) singles.value = includeSingles
    const next = new Set(selected.value)
    for (const {id} of items) {
      if (typeof choice === "boolean" ? choice : choice.has(id)) next.add(id)
      else next.delete(id)
    }
    selected.value = next
  }
  function clear() {
    name.value = message.value = ""
    bytes.value = 0
    phase.value = "idle"
    progress.value = view.value = undefined
    selected.value = new Set()
    singles.value = false
  }
  function reset() { host.postMessage("cancel"); clear() }
  function afterPaint(cmd: Message) {
    nextTick(() => requestAnimationFrame(() => requestAnimationFrame(() => host.postMessage(cmd))))
  }
  onMounted(() => {
    host.addEventListener("message", ({data: msg}) => {
      switch (msg.type) {
        case "begin":
          clear()
          name.value = msg.name
          bytes.value = msg.bytes
          phase.value = "analyzing"
          break
        case "progress": progress.value = msg.value; break
        case "reset": clear(); break
        case "error":
          clear()
          phase.value = "error"
          message.value = errors[msg.code] ?? "无法读取此工作簿，请使用可信的 XLSX 或 XLS 文件。"
          break
        case "report": {
          view.value = msg.view
          const defaults = new Set(msg.view.catalog.rules.filter(r => r.optional === false).map(r => r.id))
          selected.value = new Set(msg.view.regular.actions.filter(a => defaults.has(a.rule)).map(a => a.id))
          phase.value = "review"
          afterPaint("review")
        }
      }
    })
    host.postMessage("loaded")
    // Two animation frames alone can precede the first composite on RDP.
    // Wait for the browser's paint timing entry before removing the picker.
    let done = false
    const observer = new PerformanceObserver(entries => {
      if (entries.getEntriesByName("first-contentful-paint").length) finish()
    })
    function finish() {
      if (done) return
      done = true
      observer.disconnect()
      afterPaint("painted")
    }
    observer.observe({ type: "paint", buffered: true })
    setTimeout(finish, 3000)
  })
  return { phase, name, bytes, busy, message, progress, catalog, analysis, plan, selected, display, nameOptions, actions,
    log: ref(), result: ref(), noticeLog: ref(false), download: ref(""), downloadName: ref(""),
    canExecute: ref(false), dismiss: reset, reset, cancel: reset, select, start: () => host.postMessage("open") }
}
