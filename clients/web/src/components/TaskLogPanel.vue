<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue"
import { Check, ChevronDown, CircleAlert, Clock3, Copy, Info, LockKeyhole, RefreshCw } from "@lucide/vue"
import { Button } from "@/components/ui/button"
import type { TaskLog, Snapshot } from "@/taskLog"
import Modal from "./Modal.vue"

import { productName } from "@/host"
const { log } = defineProps<{ log: TaskLog }>()
const visible = ref(false)
const manual = ref(false)
const copied = ref(false)
const frozen = shallowRef<Snapshot>()
const preview = ref<HTMLTextAreaElement>()
const list = ref<HTMLOListElement>()
const rows = computed(() => log.entries.filter(row => row.label)
  .filter((row, i, all) => !i || row.label !== all[i - 1]!.label))
const warning = computed(() => !!log.wait || log.failed)
let token = 0
let timeout: number | undefined
let follow = true

function time(ms: number) {
  if (ms < 1000) return ms + " 毫秒"
  return (ms / 1000).toFixed(ms < 100_000 ? 2 : 0) + " 秒"
}

function resetFeedback() {
  token++
  window.clearTimeout(timeout)
  manual.value = copied.value = false
}
function scrollToLatest() {
  void nextTick(() => {
    if (list.value && !frozen.value) list.value.scrollTop = list.value.scrollHeight
  })
}
function open() {
  follow = visible.value = true
  scrollToLatest()
}
function clear() {
  resetFeedback()
  visible.value = false
  frozen.value = undefined
}
function dismiss() {
  clear()
  void nextTick(() => {
    // The opener may have disappeared while the background task completed.
    if (document.activeElement === document.body)
      document.getElementById("page-title")?.focus({ preventScroll: true })
  })
}
function refresh() {
  resetFeedback()
  const el = list.value
  if (el && !frozen.value) follow = el.scrollHeight - el.scrollTop - el.clientHeight <= 8
  frozen.value = log.snapshot()
  void nextTick(() => { if (preview.value) preview.value.scrollTop = 0 })
}
function toggle() {
  if (!frozen.value) refresh()
  else {
    resetFeedback()
    frozen.value = undefined
    if (follow) scrollToLatest()
  }
}
async function copy() {
  resetFeedback()
  const id = token
  const snapshot = frozen.value ?? log.snapshot()
  try {
    await navigator.clipboard.writeText(snapshot.text)
    if (id !== token) return
    copied.value = true
    timeout = window.setTimeout(resetFeedback, 4500)
  } catch {
    if (id !== token) return
    frozen.value = snapshot
    manual.value = true
    if (!visible.value) open()
    await nextTick()
    if (id !== token) return
    preview.value?.focus({ preventScroll: true })
    preview.value?.select()
    if (preview.value) preview.value.scrollTop = 0
  }
}

// Follow the live tail only if the user was already there. A technical
// snapshot stays unchanged even when the worker finishes or fails.
watch(() => log.entries, () => {
  const el = list.value
  if (!el || frozen.value || el.scrollHeight - el.scrollTop - el.clientHeight > 8) return
  if (window.getSelection()?.isCollapsed === false) return
  void nextTick(() => { if (list.value === el) el.scrollTop = el.scrollHeight })
})
watch(() => log, clear, { flush: "sync" })
onBeforeUnmount(resetFeedback)
defineExpose({ open, copy })
</script>

<template>
  <Modal v-if="visible" id="task-log" title="本次处理日志" @dismiss="dismiss">
    <template #header>
      <p class="muted text-xs">{{ productName }} · 仅记录本次任务</p>
    </template>
    <div class="log-content">
      <p :class="['log-summary', { warning }]">
        <Clock3 v-if="log.wait" /><CircleAlert v-else-if="warning" /><Info v-else />
        <span>{{ log.summary }}</span>
      </p>
      <ol v-show="!frozen" ref="list" class="log-timeline" aria-label="处理步骤" tabindex="0">
        <li v-for="row in rows" :key="row.seq">
          <span class="log-time">{{ time(row.ms) }}</span>
          <span class="log-point" aria-hidden="true"></span>
          <span>{{ row.label }}</span>
        </li>
      </ol>
      <div v-if="frozen" class="log-detail" id="log-detail">
        <div class="log-detail-bar">
          <span>已固定于 {{ time(frozen.ms) }}</span>
          <Button id="log-refresh" size="sm" variant="ghost" @click="refresh"><RefreshCw />更新到最新</Button>
        </div>
        <p v-if="manual" id="log-manual" class="warning" role="status">未能自动复制，已选中日志。请按 Ctrl+C、⌘C 或长按复制。</p>
        <textarea ref="preview" id="log-preview" :value="frozen.text" aria-label="要复制的日志内容"
          readonly spellcheck="false" autocapitalize="off" autocomplete="off" />
      </div>
      <button id="log-toggle" class="log-toggle" type="button" :aria-expanded="!!frozen" @click="toggle">
        <ChevronDown :size="16" />{{ frozen ? "返回处理步骤" : "预览要复制的技术详情" }}
      </button>
    </div>
    <template #footer>
      <div class="log-footer">
        <p><LockKeyhole :size="15" /><span>不含文件名或表格内容，不会自动发送。<br>请在刷新或换文件前复制日志。</span></p>
        <Button id="log-copy" class="log-copy" @click="copy">
          <Check v-if="copied" /><Copy v-else />{{ copied ? "已复制" : "复制日志" }}
        </Button>
      </div>
      <p v-if="copied" class="log-confirm" role="status">日志已复制，请粘贴到发给开发者的消息中。</p>
    </template>
  </Modal>
  <div v-else-if="copied" class="log-toast" role="status">
    <Check :size="17" />日志已复制，请粘贴到发给开发者的消息中。
  </div>
</template>
