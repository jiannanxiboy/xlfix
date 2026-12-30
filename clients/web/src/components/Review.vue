<script setup lang="ts">
import { computed, nextTick, ref, useTemplateRef } from "vue"
import PerformanceReport from "./PerformanceReport.vue"
import { inspectPerformance, gradeLabels } from "@/performance"
import { ChevronRight, CircleCheck, CircleHelp, Clock, FileSpreadsheet, Files, ListChecks, TriangleAlert } from "@lucide/vue"
import { hasStorage, storageReport } from "@/storage"
import { Button } from "@/components/ui/button"
import type { Job } from "@/job"
import { decisions, quantity } from "@/presentation"
import { size } from "@/text"
import ActionList from "./ActionList.vue"
import WorkbookName from "./WorkbookName.vue"

const { job } = defineProps<{ job: Job }>()
const { actions, analysis, catalog, selected, display, nameOptions, canExecute, name, bytes, message, plan } = job
const groups = computed(() => decisions(actions.value, catalog.value!.rules, display.value, nameOptions.value))
const hasSelection = computed(() => actions.value.some(a => selected.value.has(a.id)))
const needsConfirmation = computed(() => actions.value.some(a => a.requires_confirmation && selected.value.has(a.id)))
const sheets = computed(() => analysis.value?.report.metrics.sheets)
const showReport = ref(false)
const actionList = useTemplateRef<InstanceType<typeof ActionList>>("actionList")
// Build cards only when opened. No analysis, preview or selection change on navigation.
const diagnosis = computed(() => {
  try {
    return inspectPerformance(analysis.value?.report, analysis.value?.performance)
  } catch {
    // Optional evidence must never make the original plan inaccessible.
    return undefined
  }
})
const performance = computed(() => plan.value?.blake3 === analysis.value?.report.blake3 ? diagnosis.value : undefined)
const reportView = useTemplateRef<InstanceType<typeof PerformanceReport>>("reportView")
const hasSize = computed(() => performance.value && analysis.value?.report.format === "xlsx" &&
  hasStorage(analysis.value.performance, bytes.value))
const storage = computed(() => hasSize.value ? storageReport(analysis.value!.performance!, bytes.value) : undefined)
const unavailable = ref(false)
async function openStorage() {
  if (!showReport.value) await openReport()
  await reportView.value?.openSize()
}
async function openReport() {
  try {
    if (!performance.value?.cards.length) return
  } catch {
    unavailable.value = true
    return
  }
  showReport.value = true
  await nextTick()
  document.getElementById("diagnosis-tab")?.focus({ preventScroll: true })
}
async function openPlan(key?: string) {
  showReport.value = false
  await nextTick()
  if (key && actionList.value?.focusGroup(key)) return
  document.getElementById("plan-tab")?.focus()
}
</script>

<template>
  <div class="review">
    <header class="file-row">
      <span class="file-icon"><FileSpreadsheet :size="24" aria-hidden="true" /></span>
      <div class="min-w-0">
        <h1 id="page-title" tabindex="-1" class="filename font-semibold"><WorkbookName :name="name" /></h1>
        <p v-if="job.origin.value" id="source" class="text-sm muted">{{ job.origin.value }}</p>
        <div class="file-meta">
          <span>{{ size(bytes) }}</span>
          <template v-if="sheets != null"><span aria-hidden="true">·</span>{{ quantity(sheets, '张工作表') }}</template>
          <button v-if="hasSize && !unavailable" type="button" id="view-size" class="text-primary inline-flex min-h-5.5 items-center rounded hover:underline"
            aria-label="查看文档体积占用" @click="openStorage">查看占用<ChevronRight :size="14" aria-hidden="true" /></button>
        </div>
      </div>
      <div v-if="performance && !unavailable" class="review-switch" role="group" aria-label="切换视图">
        <button id="plan-tab" :aria-pressed="!showReport" @click="openPlan()">
          <ListChecks :size="16" aria-hidden="true" />处理方案
        </button>
        <button id="diagnosis-tab" :aria-pressed="showReport" @click="openReport"
          :data-grade="performance.state" :aria-label="'性能诊断，' + gradeLabels[performance.state]">
          <component :is="performance.state === 'clear' ? CircleCheck : performance.state === 'unknown' ? CircleHelp :
            performance.state === 'watch' ? Clock : TriangleAlert" :size="16" aria-hidden="true" />性能诊断
        </button>
      </div>
    </header>
    <div v-if="message" role="alert" class="warning my-3">{{ message }}<slot name="feedback" /></div>
    <PerformanceReport v-if="showReport && performance" ref="reportView" :report="performance" :storage="storage"
      :groups="groups" :selected="selected" @plan="openPlan" />
    <template v-else-if="plan">
      <ActionList v-if="groups.length" ref="actionList" :groups="groups" :display="display" :selected="selected"
        :no-repairs="analysis?.repair.actions.length === 0" @select="job.select" />
      <div v-else class="surface text-center py-10 px-5 mt-6">
        <ListChecks :size="34" class="mx-auto mb-3 muted" aria-hidden="true" />
        <h2 class="font-semibold">当前没有可用的处理项</h2>
        <p class="muted mt-1 text-sm"><button v-if="performance && !unavailable" class="text-primary" @click="openReport">查看性能诊断</button>
          <template v-else>请在 Excel 中核实。</template></p>
      </div>
      <div class="review-footer">
        <p v-if="needsConfirmation" id="confirm-note">
          <TriangleAlert :size="16" aria-hidden="true" />生成副本即确认执行已勾选的风险操作。
        </p>
        <Button id="execute" size="lg" class="cta" :disabled="!canExecute"
          :aria-describedby="needsConfirmation ? 'confirm-note' : undefined" @click="job.execute()">
          <Files />{{ hasSelection ? '生成副本' : '生成原样副本' }}
        </Button>
      </div>
    </template>
  </div>
</template>
