<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue"
import {
  CircleHelp, Check, LockKeyhole, X, FolderOpen, Download, Sun, Moon,
  LoaderCircle, CircleAlert, ShieldCheck, ChevronDown, ArrowRight, Files, BookOpen, House, FileSpreadsheet,
  Clock3, Copy, FileText
} from "@lucide/vue"
import { Button } from "@/components/ui/button"
import WorkbookArt from "@/components/WorkbookArt.vue"
import WorkbookName from "@/components/WorkbookName.vue"
import IconHint from "@/components/IconHint.vue"
import Review from "@/components/Review.vue"
import ActionList from "@/components/ActionList.vue"
import LogActions from "@/components/LogActions.vue"
import Modal from "@/components/Modal.vue"
import TaskLogPanel from "@/components/TaskLogPanel.vue"
import { useJob } from "./job"
import { productName, type ClientHost } from "./host"
import { size, outcome, stages } from "./text"
import { decisions } from "./presentation"

const { host } = defineProps<{ host: ClientHost }>()
const desktop = host.desktop
const presented = ref(!desktop)
const maxSize = size(host.inputBytes)
const job = useJob(host)
const applied = computed(() => decisions(job.result.value?.applied.actions ?? [], job.catalog.value?.rules ?? [], job.display.value))
const { name, phase, busy, cancelling, progress, message, result, download, downloadName, log, noticeLog } = job
const home = computed(() => phase.value === "idle" || phase.value === "error")
const picker = ref<HTMLInputElement>()
const help = ref(false)
const panel = ref<InstanceType<typeof TaskLogPanel>>()
const announcement = ref("")
const dragging = ref(false)
const dark = ref(window.matchMedia("(prefers-color-scheme: dark)").matches)
const percent = computed(() => {
  if (log.value) return log.value.percent
  const p = progress.value
  return p?.total && p.completed !== null ? Math.min(100, Math.round(100 * p.completed / p.total)) : null
})
function viewLog() {
  help.value = false
  panel.value?.open()
}
function copyLog() { void panel.value?.copy() }
watch(() => log.value?.wait, (wait, previous) => {
  if (wait && !previous) announcement.value = "处理用时较长，可继续等待，或复制日志发给开发者。"
  if (!wait) {
    announcement.value = previous && log.value?.resumed && busy.value ? "处理进度已恢复。" : ""
    if (busy.value && document.activeElement?.closest("#log-wait"))
      document.getElementById("view-log")?.focus({ preventScroll: true })
  }
})
function pick() {
  if (busy.value) return
  if (desktop) desktop.pick()
  else picker.value?.click()
}
function inputChanged() {
  const input = picker.value!
  if (input.files) void job.start(input.files)
  input.value = ""
}
function drag(e: DragEvent) {
  e.preventDefault()
  const data = e.dataTransfer
  if (!data?.types.includes("Files")) return
  if (busy.value || document.querySelector("dialog[open]")) {
    dragging.value = false
    data.dropEffect = "none"
    return
  }
  data.dropEffect = "copy"
  dragging.value = e.type === "dragover"
  if (e.type === "drop") void job.start(data.files)
}
function leave(e: DragEvent) { if (!e.relatedTarget) dragging.value = false }
function clear() {
  dragging.value = false
  if (picker.value) picker.value.value = ""
  help.value = false
  job.reset()
}
function restore(e: PageTransitionEvent) { if (e.persisted) clear() }
watch(phase, async () => {
  dragging.value = false
  await nextTick()
  window.scrollTo(0, 0)
  if (!document.querySelector("dialog[open]")) document.getElementById("page-title")?.focus({preventScroll: true})
})
let detach: (() => void) | undefined
onMounted(() => {
  detach = desktop?.mount({
    present: () => { presented.value = true },
    selected: input => { void job.accept(input) },
    rejected: job.rejected,
    help: () => { help.value = true },
    theme: value => { dark.value = value },
    revealFailed: () => { message.value = "无法打开所在文件夹，请在保存位置查看副本。" }
  })
  window.addEventListener("dragover", drag)
  window.addEventListener("dragleave", leave)
  window.addEventListener("drop", drag)
  window.addEventListener("pagehide", clear)
  window.addEventListener("pageshow", restore)
})
onUnmounted(() => {
  detach?.()
  window.removeEventListener("dragover", drag)
  window.removeEventListener("dragleave", leave)
  window.removeEventListener("drop", drag)
  window.removeEventListener("pagehide", clear)
  window.removeEventListener("pageshow", restore)
  clear()
})
</script>

<template>
  <div :inert="!presented" :class="['app', { dark }]" :data-phase="phase">
    <header class="top">
      <div class="nav flex h-full items-center justify-between">
        <IconHint id="home" class="brand-mark" :label="busy ? '取消处理并清空任务和日志' : log ? '返回首页并清空任务和日志' : '返回文件选择页'" @click="clear">
          <svg viewBox="0 0 32 32" fill="none" aria-hidden="true">
            <rect x="6" y="6" width="20" height="20" rx="4" stroke="white" stroke-width="2.2"/>
            <path d="M6 13H26M6 19.5H13M13 13V26" stroke="white" stroke-width="2"/>
            <path d="m16 19.5 2.5 2.4 4.4-5" stroke="white" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>
          </svg>
          <House :size="21" aria-hidden="true" />
        </IconHint>
        <nav v-if="presented" aria-label="应用工具" class="flex items-center gap-1">
          <IconHint v-if="home && !desktop" as="a" id="github" label="在 GitHub 查看源码（新标签页）"
            href="https://github.com/jiannanxiboy/xlfix" target="_blank" rel="noopener noreferrer">
            <svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
              <path d="M8 0C3.58 0 0 3.58 0 8a8 8 0 0 0 5.47 7.59c.4.07.55-.17.55-.38v-1.49c-2.23.48-2.7-1.07-2.7-1.07-.36-.92-.89-1.17-.89-1.17-.73-.5.05-.49.05-.49.8.06 1.23.83 1.23.83.71 1.22 1.87.87 2.32.67.07-.52.28-.87.51-1.07-1.78-.2-3.65-.89-3.65-3.96 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.22 2.2.82A7.6 7.6 0 0 1 8 3.74c.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.28.82 2.15 0 3.08-1.87 3.75-3.66 3.95.29.25.55.74.55 1.49v2.31c0 .21.14.46.55.38A8 8 0 0 0 8 0Z"/>
            </svg>
          </IconHint>
          <IconHint id="help" label="使用帮助" aria-haspopup="dialog" @click="help = true">
            <CircleHelp :size="20" />
          </IconHint>
          <IconHint id="theme" :label="dark ? '切换浅色模式' : '切换深色模式'" @click="dark = !dark">
            <Sun v-if="dark" :size="20"/><Moon v-else :size="19"/>
          </IconHint>
        </nav>
      </div>
    </header>

    <main class="workspace" :class="{ home: home && presented }">
      <input v-if="!desktop" id="file" ref="picker" type="file" hidden accept=".xlsx,.xls" aria-label="选择工作簿" @change="inputChanged">
      <template v-if="home && presented">
        <header class="intro">
          <h1 id="page-title" tabindex="-1">Excel 工作簿修复</h1>
          <p>先看诊断结果，再选择修复或优化项目。</p>
        </header>
        <div v-if="message" :class="['notice', { warning: phase === 'error' }]" role="alert">
          <CircleAlert v-if="phase === 'error'" :size="18" aria-hidden="true" />
          <div class="notice-content">
            <span>{{ message }}</span>
            <LogActions v-if="noticeLog && log" :copyable="phase === 'error' || log.warned" @open="viewLog" @copy="copyLog" />
          </div>
          <Button variant="ghost" aria-label="关闭提示" size="icon-sm" @click="job.dismiss"><X /></Button>
        </div>
        <section id="drop" :class="['surface', 'drop', { dragging }]" aria-label="选择或拖放工作簿" @click="pick">
          <div class="drop-art"><WorkbookArt /></div>
          <div class="drop-actions">
            <Button class="cta" id="choose" size="lg" aria-describedby="formats" @click.stop="pick">
              <FolderOpen />选择文件
            </Button>
            <span>{{ dragging ? '松开开始诊断' : '或将工作簿拖到这里' }}</span>
          </div>
          <p id="formats">支持 XLSX 和 XLS <span aria-hidden="true">·</span> 最大 {{ maxSize }}</p>
        </section>
        <p class="privacy-note">
          <LockKeyhole :size="16" aria-hidden="true" />仅在本机处理，原件保持不变
        </p>
      </template>

      <template v-else-if="busy || !presented">
        <section class="surface outcome processing">
          <div class="status-icon"><LoaderCircle class="animate-spin" :size="28" aria-hidden="true" /></div>
          <h1 id="page-title" tabindex="-1">{{ phase === 'writing' ? '正在生成副本' : '正在诊断工作簿' }}</h1>
          <p v-if="presented" class="muted"><WorkbookName :name="name" /></p>
          <div class="progress-info">
            <span>{{ log?.current ?? (progress ? stages[progress.stage] : '正在准备本机引擎') }}</span>
            <span v-if="percent !== null" class="tabular-nums">{{ percent }}%</span>
          </div>
          <div class="progress-track">
            <progress class="progress" :value="percent ?? undefined" max="100" aria-label="当前阶段进度"></progress>
          </div>
          <div v-if="log" class="progress-meta">
            <span class="tabular-nums">已用 {{ log.elapsed }} 秒</span>
            <button type="button" id="view-log" class="log-link" aria-haspopup="dialog" @click="viewLog">
              <FileText :size="15" />查看日志
            </button>
          </div>
          <Button v-if="presented" id="cancel" variant="outline" :disabled="cancelling" @click="job.cancel()">{{ cancelling ? "正在取消…" : "取消处理" }}</Button>
          <span class="sr-only" role="status">{{ announcement }}</span>
          <div v-if="log?.wait" id="log-wait" class="warning log-wait">
            <Clock3 :size="17" aria-hidden="true" />
            <div><p>{{ log.delay }}</p><p>可继续等待，或将日志发给开发者。</p></div>
            <Button class="copy-log" variant="outline" @click="copyLog"><Copy />复制日志</Button>
          </div>
        </section>
      </template>

      <Review v-else-if="phase === 'review'" :job="job">
        <template #feedback>
          <LogActions v-if="noticeLog && log" copyable @open="viewLog" @copy="copyLog" />
        </template>
      </Review>

      <section v-else-if="result" class="surface outcome">
        <div class="status-icon"><Check :size="28" aria-hidden="true" /></div>
        <h1 id="page-title" tabindex="-1">{{ desktop ? "副本已保存" : "副本已就绪" }}</h1>
        <p class="muted" role="status">{{ outcome(result, applied.length) }}</p>
        <div class="file-row output-file">
          <FileSpreadsheet :size="28" aria-hidden="true" />
          <div class="min-w-0">
            <p class="filename font-semibold"><WorkbookName :name="downloadName" /></p>
            <div class="file-meta">
              <span>原件 {{ size(result.input_bytes) }}</span>
              <ArrowRight :size="14" aria-hidden="true" />
              <span>副本 {{ size(result.output_bytes) }}</span>
            </div>
          </div>
        </div>
        <div class="outcome-actions">
          <Button v-if="desktop" id="reveal" size="lg" class="cta" @click="desktop.reveal()">
            <FolderOpen />打开所在文件夹
          </Button>
          <Button v-else as="a" id="download" size="lg" class="cta" :href="download" :download="downloadName" @click="job.downloaded">
            <Download />下载副本
          </Button>
          <Button variant="ghost" size="lg" id="clear" @click="clear"><FolderOpen />处理其他文件</Button>
        </div>
        <p v-if="desktop" class="download-note">请在 Excel 中核对副本的内容、格式和外部链接。</p>
        <p v-else class="download-note">请先下载副本，再关闭页面或拖入下一个工作簿。</p>
        <p v-if="message" role="alert" class="warning mt-4">{{ message }}</p>
        <details v-if="result.applied.actions.length" class="applied">
          <summary>查看已执行的操作 <ChevronDown class="chevron" :size="16"/></summary>
          <ActionList :groups="applied" :display="job.display.value" />
        </details>
      </section>
    </main>

    <div v-if="dragging && !home" class="drop-overlay" role="status">
      <div class="surface">
        <FileSpreadsheet class="mx-auto mb-3 text-primary" :size="40" />
        <p class="text-xl font-semibold">松开即可诊断新工作簿</p>
        <p class="muted mt-2 text-sm">{{ result ? desktop ? '已保存的副本会保留' : '切换后将无法下载当前副本' : '当前的勾选不会保留' }}</p>
      </div>
    </div>

    <TaskLogPanel v-if="log" ref="panel" :log="log" />
    <Modal v-if="help" id="help-dialog" title="使用帮助" heading-id="help-title" close-label="关闭帮助" @dismiss="help = false">
      <div class="help-content" tabindex="0" role="region" aria-label="使用说明">
        <button v-if="log" class="log-link" id="help-log" type="button" aria-haspopup="dialog" @click="viewLog">
          <FileText :size="15" />查看本次日志
        </button>
        <h3><BookOpen/>如何处理工作簿</h3>
        <ol class="help-steps">
          <li>选择或拖入可信的工作簿，诊断会自动开始。</li>
          <li>建议项已默认勾选。点规则行切换勾选，用“全选”切换整组。点右侧数量调整明细。</li>
          <li>点警告图标查看风险。点“生成副本”即确认执行勾选项，{{ desktop ? '随后选择新的保存位置' : '完成后点“下载副本”' }}。</li>
        </ol>
        <p>悬停或用键盘聚焦英文标签可查看中文说明。点左上角图标返回首页，也可直接拖入下一份文件。<template v-if="!desktop">切换前请先下载需要保留的副本。</template></p>
        <h3><Files/>支持哪些文件</h3>
          <p>支持 {{ maxSize }} 以内的 XLSX 和 Excel 97–2003 XLS（BIFF8）。不支持宏、加密、签名或 XLSB，也无法修复所有损坏。超过上限请先拆分文件<template v-if="!desktop">，浏览器内存不足时可改用本机原生版</template>。</p>
        <h3><ShieldCheck/>如何保护文件</h3>
        <p v-if="desktop">在本机诊断和生成副本，不上传文件或报告。选择文件只读取磁盘版本，不含尚未保存的编辑。另存时不会覆盖已有文件，也不会修改 Excel 中打开的工作簿。</p>
        <p v-else>分析和修复均在本机完成，文件和报告不会上传。下载时请选择新文件名，保留原件并检查副本。刷新或离开将清除本次任务。</p>
        <h3><Clock3/>处理时间过长怎么办</h3>
        <p>点进度条下的“查看日志”，无需取消处理。可复制日志发给开发者，并说明当时的操作和能否复现。日志包含运行环境、文件规模和处理过程，不含文件名或表格内容。取消后仍可查看，刷新、换文件或点左上角清空任务会删除日志。</p>
        <div class="muted text-xs mt-6">{{ productName }} · 可离线使用</div>
      </div>
    </Modal>
  </div>
</template>
