import { computed, ref, shallowReactive, shallowRef, watch } from "vue"
import { EngineError, PROTOCOL_VERSION } from "@xlfix/sdk"
import type { Action, Analysis, Capabilities, Display, Execution, Plan } from "@xlfix/sdk"
import type { ClientHost, Input, InputError, JobProgress, JobSession } from "./host"
import { errors, size } from "./text"
import { TaskLog } from "./taskLog"

type Phase = "idle" | "analyzing" | "review" | "writing" | "done" | "error"

function tooLarge(limit: number) {
  return "文件超过 " + size(limit) + "，请拆分后再处理。"
}

function fileError(files: FileList, limit: number, available: boolean) {
  if (files.length !== 1) return errors.MULTIPLE
  if (!available) return errors.RUNTIME
  const file = files[0]!
  if (!file.size) return errors.EMPTY
  if (/\.xlsm$/i.test(file.name)) return errors.MACRO_ENABLED
  if (/\.xlsb$/i.test(file.name)) return errors.BINARY_WORKBOOK
  if (!/\.xlsx?$/i.test(file.name)) return errors.UNSUPPORTED_FORMAT
  if (file.size > limit) return tooLarge(limit)
}

export function useJob(host: ClientHost) {
  const { desktop } = host
  const cancelling = ref(false)
  const origin = ref("")
  let clearOnCancel = false
  const phase = ref<Phase>("idle")
  const name = ref("")
  const bytes = ref(0)
  const message = ref("")
  const log = shallowRef<TaskLog>()
  const noticeLog = ref(false)
  const progress = shallowRef<JobProgress>()
  const analysis = shallowRef<Analysis>()
  const standard = shallowRef<Plan>()
  const extended = shallowRef<Plan>()
  const singles = ref(false)
  const plan = computed(() => singles.value ? extended.value : standard.value)
  const display = shallowRef<Display>({})
  const selected = shallowRef(new Set<string>())
  const catalog = shallowRef<Capabilities>()
  const result = shallowRef<Execution>()
  const download = ref("")
  const downloadName = ref("")
  const busy = computed(() => phase.value === "analyzing" || phase.value === "writing")
  const actions = computed(() => plan.value?.actions ?? [])
  const canExecute = computed(() => phase.value === "review" && !!plan.value)
  const nameOptions = computed(() => {
    const expanded = extended.value?.actions.find(a => a.rule === "dead-names")
    if (!expanded) return
    return { singles: singles.value, expanded, regular: standard.value?.actions.find(a => a.rule === "dead-names") }
  })
  let session: JobSession | undefined

  // Diagnostics have an independent lifetime. Never make a repair depend on logging.
  function record(update: (task: TaskLog) => void) {
    if (!log.value) return
    try { update(log.value) } catch { /* retain the last usable snapshot */ }
  }
  watch(busy, (running, _, cleanup) => {
    if (!running) return
    const tick = () => record(task => task.tick())
    const timer = window.setInterval(tick, 1000)
    document.addEventListener("visibilitychange", tick)
    cleanup(() => {
      window.clearInterval(timer)
      document.removeEventListener("visibilitychange", tick)
    })
  }, { flush: "sync" })

  function release() {
    session?.dispose()
    session = undefined
    cancelling.value = false
    progress.value = undefined
    standard.value = extended.value = undefined
    singles.value = false
    analysis.value = undefined
    selected.value = new Set()
  }

  function discardWorkbook() {
    release()
    if (download.value) URL.revokeObjectURL(download.value)
    download.value = downloadName.value = name.value = message.value = ""
    result.value = undefined
    catalog.value = undefined
    display.value = {}
    bytes.value = 0
    origin.value = ""
    phase.value = "idle"
  }

  function reset() {
    if (desktop && busy.value) return cancel(true)
    desktop?.home()
    clear()
  }

  function clear() {
    log.value = undefined
    noticeLog.value = false
    discardWorkbook()
  }

  function dismiss() {
    message.value = ""
    noticeLog.value = false
    if (phase.value === "error") phase.value = "idle"
  }

  function cancelled() {
    if (clearOnCancel) {
      desktop?.home()
      clear()
      return
    }
    record(task => task.cancel())
    discardWorkbook()
    noticeLog.value = true
    message.value = errors.CANCELLED
  }

  function cancel(clearAll = false) {
    if (cancelling.value || !busy.value) return
    clearOnCancel = clearAll
    session?.cancel()
    // Native cancellation is cooperative. A publication that already won
    // the race must be allowed to return its real success or failure.
    if (desktop && session) cancelling.value = true
    else cancelled()
  }

  function fail(error: unknown, reason = explain(error)) {
    if (error instanceof EngineError && error.code === "CANCELLED") return cancelled()
    record(task => task.fail(error))
    discardWorkbook()
    noticeLog.value = true
    message.value = reason
    phase.value = "error"
  }

  function explain(e: unknown) {
    if (desktop && e instanceof EngineError && e.code === "FORMAT_MISMATCH" && e.recovery === "choose_destination")
      return "请选择与原件扩展名相同的新文件名。"
    return errors[e instanceof EngineError && Object.hasOwn(errors, e.code) ? e.code : "RUNTIME"]
  }

  function rejected(reason: InputError | string) {
    const issue = Object.hasOwn(errors, reason) ? errors[reason as InputError] : reason
    noticeLog.value = false
    if (phase.value === "review" || phase.value === "done") message.value = "未切换工作簿。" + issue
    else {
      message.value = issue
      phase.value = "error"
    }
  }

  function start(files: FileList) {
    if (busy.value || !files.length) return
    const issue = fileError(files, catalog.value?.limits.input_bytes ?? host.inputBytes, host.available)
    if (issue) return rejected(issue)
    const file = files[0]!
    if (desktop) desktop.drop(file)
    else void accept(file)
  }

  async function accept(file: Input) {
    if (busy.value) return
    clear()
    clearOnCancel = false
    if ("ticket" in file) {
      origin.value = { external: "", saved: "已保存版本", dirty: "已保存版本，未包含当前未保存的改动",
        snapshot: "当前编辑快照，包含点击时的未保存内容" }[file.origin]
    }
    try {
      log.value = shallowReactive(new TaskLog(/\.xls$/i.test(file.name) ? "xls" : "xlsx", file.size))
    } catch { /* Work even if the environment cannot create a log. */ }
    name.value = file.name
    bytes.value = file.size
    phase.value = "analyzing"
    let active: JobSession | undefined
    try {
      active = session = host.open(file, {
        onTrace: event => { if (active === session) record(task => task.trace(event)) },
        onProgress: p => {
          if (active !== session) return
          progress.value = p
          record(task => task.progress(p))
        }
      })
      record(task => task.begin("capabilities"))
      const caps = await active.capabilities()
      if (session !== active) return
      if (caps.protocol_version !== PROTOCOL_VERSION || caps.publication !== (desktop ? "new_file" : "blob") || !caps.offline)
        throw new EngineError("PROTOCOL")
      record(task => task.received(undefined, caps.engine_version))
      if (file.size > caps.limits.input_bytes)
        return fail(new EngineError("TOO_LARGE", "inspect", "reduce_file"), tooLarge(caps.limits.input_bytes))
      catalog.value = caps
      record(task => task.begin("analyze"))
      const { data, stats } = await active.analyze()
      if (session !== active) return
      // The native worker may have posted a successful result just before
      // receiving Cancel. A read-only result can still be discarded safely.
      if (cancelling.value) return cancelled()
      record(task => task.received(stats, data.engine_version, data.report.metrics.sheets))
      progress.value = undefined
      const rules = caps.rules.filter(r => r.format === data.report.format)
      const include = rules.filter(r => r.optional).map(r => r.id)
      const options = { scope: "optimize" as const, include }
      let regular = data.optimize
      if (data.report.optional?.length) {
        record(task => task.begin("preview"))
        regular = await active.preview(options)
        if (session !== active) return
        if (cancelling.value) return cancelled()
        record(task => task.received())
      }
      // Both name rules depend on this policy. Keep the engine's complete plans so
      // the dialog can switch scopes locally and discard the draft on cancel.
      const checkNames = include.includes("dead-names") && (
        (data.report.metrics.single_char_names_candidates ?? 0) > 0 || regular.actions.some(a => a.rule === "dead-names")
      )
      let expanded: Plan | undefined
      if (checkNames) {
        record(task => task.begin("preview_single"))
        expanded = await active.preview({ ...options, dead_names: "single" })
        if (session !== active) return
        if (cancelling.value) return cancelled()
        record(task => task.received())
      }
      standard.value = regular
      extended.value = expanded
      const defaults = new Set(rules.filter(r => r.optional === false).map(r => r.id))
      selected.value = new Set(regular.actions.filter(a => defaults.has(a.rule)).map(a => a.id))
      analysis.value = data
      display.value = data.display ?? {}
      progress.value = undefined
      record(task => task.review())
      phase.value = "review"
      desktop?.reviewReady()
    } catch (e) {
      if (session === active) fail(e)
    }
  }

  // Remember choices by ID across scopes. Only actions from the active plan can run.
  function select(items: Action[], choice: boolean | Set<string>, includeSingles?: boolean) {
    if (includeSingles !== undefined && extended.value) singles.value = includeSingles
    const next = new Set(selected.value)
    for (const { id } of items) {
      const on = typeof choice === "boolean" ? choice : choice.has(id)
      if (on) next.add(id)
      else next.delete(id)
    }
    selected.value = next
  }

  async function execute() {
    const active = session
    if (!active || !canExecute.value || !plan.value) return
    const payload = { ...plan.value, actions: actions.value.filter(a => selected.value.has(a.id)) }
    // Generate copy confirms exactly the selected actions in this preview.
    const confirmed = payload.actions.filter(a => a.requires_confirmation).map(a => a.id)
    phase.value = "writing"
    message.value = ""
    noticeLog.value = false
    record(task => task.begin("execute", payload.actions, confirmed.length, singles.value))
    try {
      const output = await active.execute(payload, confirmed)
      if (session !== active) return
      if (output === null) {
        record(task => task.saveDismissed())
        progress.value = undefined
        cancelling.value = false
        phase.value = "review"
        return
      }
      record(task => task.received(output.stats))
      if ("saved" in output) downloadName.value = output.saved
      else {
        const ext = analysis.value!.report.format
        const scopes = new Set(output.data.applied.actions.map(a => a.scope))
        const suffix = !scopes.size ? "副本" : scopes.size > 1 ? "修复与优化" : scopes.has("repair") ? "修复" : "优化"
        downloadName.value = name.value.replace(/\.xlsx?$/i, "") + "-" + suffix + "." + ext
        download.value = URL.createObjectURL(output.blob)
      }
      result.value = output.data
      record(task => task.finish(output.data))
      release()
      phase.value = "done"
    } catch (e) {
      if (session !== active) return
      if (e instanceof EngineError && (e.code === "CONFIRMATION_REQUIRED" ||
          (desktop && e.origin === "client" && e.recovery === "choose_destination"))) {
        cancelling.value = false
        record(task => task.fail(e, true))
        progress.value = undefined
        phase.value = "review"
        noticeLog.value = true
        message.value = explain(e)
      } else fail(e)
    }
  }

  return { phase, name, origin, bytes, busy, cancelling, message, progress, catalog, analysis, plan, selected,
    accept, rejected,
    display, nameOptions, actions, canExecute,
    log, noticeLog, dismiss, downloaded: () => record(task => task.download()),
    download, downloadName, result, start, reset, cancel, select, execute }
}

export type Job = ReturnType<typeof useJob>
