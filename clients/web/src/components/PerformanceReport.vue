<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue"
import { useEventListener, useResizeObserver } from "@vueuse/core"
import { ArrowRight, ChartPie, ChevronDown, ChevronRight, CircleCheck, CircleHelp, Clock,
  MapPin, OctagonX, TriangleAlert, Wrench } from "@lucide/vue"
import { gaps, gradeLabels, relatedActions, type Performance } from "@/performance"
import { num, type Decision } from "@/presentation"
import { size } from "@/text"
import { percent, showSizeSummary, summary, type StorageReport } from "@/storage"
import StorageDetails from "./StorageDetails.vue"

const props = defineProps<{ report: Performance; groups: Decision[]; selected: Set<string>; storage?: StorageReport }>()
const emit = defineEmits<{ plan: [key?: string] }>()
const links = computed(() => relatedActions(props.report.input, props.report.cards, props.groups))
const icons = { blocked: OctagonX, high: TriangleAlert, watch: Clock, unknown: CircleHelp, clear: CircleCheck, info: ChartPie }
const grades = { ...gradeLabels, info: "占用分析" }
type Card = Omit<Performance["cards"][number], "state"> & {state: keyof typeof icons}
// Storage belongs to the directory and scroll tracking, but never changes a verdict.
const projects = computed<Card[]>(() => {
  const cards: Card[] = [...props.report.cards]
  if (props.storage) {
    const i = cards.findIndex(c => c.state === "unknown" || c.state === "clear")
    cards.splice(i < 0 ? cards.length : i, 0, {
      id: "size", title: "文档体积", scope: size(props.storage.total), state: "info"
    })
  }
  return cards
})
const collapsed = ref(new Set<string>(props.storage && props.storage.total < showSizeSummary ? ["size"] : []))
const first = computed(() => props.storage?.sheets[0])
const detail = ref<number>()
async function openSize(index = 0) {
  detail.value = index
  await jump("size")
}
defineExpose({ openSize })
async function backToSummary() {
  detail.value = undefined
  await jump("size")
}
const sidebar = ref<HTMLElement>()
const current = ref(projects.value[0]!.id)
const trigger = (id: string) => document.getElementById("perf-" + id)!
let frame = 0, pinned: number | undefined
function toggle(id: string) {
  if (collapsed.value.has(id)) collapsed.value.delete(id)
  else collapsed.value.add(id)
  current.value = id
}
async function jump(id: string) {
  collapsed.value.delete(id)
  current.value = id
  await nextTick()
  const button = trigger(id)
  button.focus({ preventScroll: true })
  button.scrollIntoView({ block: "start" })
  pinned = window.scrollY
}
function follow() {
  if (frame || pinned === window.scrollY) return
  frame = requestAnimationFrame(() => {
    frame = 0
    if (pinned === window.scrollY) return
    pinned = undefined
    if (!sidebar.value?.clientWidth) return
    const top = sidebar.value.getBoundingClientRect().top + 1
    const cards = projects.value
    let found = cards[0]!
    for (const card of cards) {
      if (trigger(card.id).getBoundingClientRect().top > top) break
      found = card
    }
    current.value = window.scrollY && window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 1 ?
      cards[cards.length - 1]!.id : found.id
  })
}
// On short screens reveal the active link without moving the document itself.
function revealCurrent() {
  const list = sidebar.value?.querySelector<HTMLElement>(".perf-links")
  if (!list?.clientHeight) return
  const link = list.querySelector<HTMLElement>("[aria-current]")
  if (!link) return
  const bottom = link.offsetTop + link.offsetHeight
  if (link.offsetTop < list.scrollTop) list.scrollTop = link.offsetTop
  else if (bottom > list.scrollTop + list.clientHeight) list.scrollTop = bottom - list.clientHeight
}
watch(current, revealCurrent, { flush: "post" })
useEventListener(window, "scroll", follow, { passive: true })
useResizeObserver(sidebar, () => {
  follow()
  revealCurrent()
})
onBeforeUnmount(() => cancelAnimationFrame(frame))
function actionLabel(g: Decision) {
  const n = g.actions.filter(a => props.selected.has(a.id)).length
  return "前往处理方案中的" + g.title + "，" + g.section + "，已选 " + num(n) + " / " + num(g.actions.length)
}
</script>

<template>
  <section class="performance" aria-label="性能诊断" :data-state="report.state">
    <div class="perf-margin">
      <nav ref="sidebar" class="perf-side" aria-label="诊断项目">
        <h2>诊断项目</h2>
        <div class="perf-links">
          <a v-for="c in projects" :key="c.id" :data-grade="c.state" :data-jump="c.id" :href="'#perf-' + c.id"
            :aria-label="c.title + '，' + grades[c.state]" :title="grades[c.state]"
            :aria-current="current === c.id ? 'location' : undefined" :aria-controls="'perf-' + c.id" @click.prevent="jump(c.id)">
            <component :is="icons[c.state]" :size="17" aria-hidden="true" />{{ c.title }}
          </a>
        </div>
      </nav>
    </div>
    <div class="perf-projects">
      <p v-if="report.state === 'clear'" class="perf-clear"><CircleCheck :size="17" />未见明显瓶颈</p>
      <p v-else-if="report.gap && report.state !== 'blocked'" class="muted text-sm">{{ gaps[report.gap] }}</p>
      <article v-for="c in projects" :key="c.id" :data-project="c.id" :data-grade="c.state"
        :class="{ quiet: c.state === 'clear' || c.state === 'unknown' }">
        <h3>
          <button :id="'perf-' + c.id" :aria-controls="'body-' + c.id" :aria-expanded="!collapsed.has(c.id)"
            @click="toggle(c.id)">
            <span class="perf-badge" :title="grades[c.state]">
              <component :is="icons[c.state]" :size="16" aria-hidden="true" />
              <span :class="{ 'sr-only': c.state !== 'high' && c.state !== 'watch' }">{{ grades[c.state] }}</span>
            </span>
            {{ c.title }}
            <small v-if="c.scope">{{ c.scope }}</small>
            <ChevronDown class="fold" :size="16" aria-hidden="true" />
          </button>
        </h3>
        <div v-show="!collapsed.has(c.id)" :id="'body-' + c.id" :aria-labelledby="'perf-' + c.id" role="group">
          <template v-if="c.id === 'size' && storage && first">
            <StorageDetails v-if="detail != null" :key="detail" :report="storage" :initial="detail" :groups="groups"
              @back="backToSummary" @plan="emit('plan', $event)" />
            <div v-else-if="!collapsed.has('size')" class="perf-finding">
              <div class="perf-main">
                <b><MapPin :size="16" aria-hidden="true" /><span>{{ first.name }} · <span class="whitespace-nowrap">{{ size(first.bytes) }}（{{ percent(first.bytes, storage.total) }}）</span></span></b>
                <p>{{ summary(first.items[0]!) }}</p>
                <button type="button" id="size-details" @click="openSize()">查看占用明细<ChevronRight :size="16" aria-hidden="true" /></button>
              </div>
              <div class="perf-plot">
                <button v-for="(row,i) in storage.sheets.slice(0,3)" :key="i" class="perf-bar size-bar" type="button"
                  :aria-label="row.name + '，占文档 ' + percent(row.bytes,storage.total) + '，查看组成'" @click="openSize(i)">
                  <span>{{ row.name }}</span><progress :value="row.bytes" :max="storage.total" aria-hidden="true" />
                  <b>{{ size(row.bytes) }}</b>
                </button>
              </div>
            </div>
          </template>
          <p v-else-if="c.state === 'clear' || c.state === 'unknown'" class="perf-count">{{ c.text }}</p>
          <div v-else class="perf-finding">
            <div class="perf-main">
              <b v-if="c.location"><MapPin :size="16" aria-hidden="true" />{{ c.location }}</b>
              <p v-if="c.text">{{ c.text }}</p>
              <p v-for="f in c.faults" :key="f">{{ f }}</p>
              <div v-for="item in c.related" :key="item.title + item.text" class="perf-related">
                <strong>{{ item.title }}</strong> {{ item.text }}
              </div>
              <div v-if="links.get(c.id)?.length" class="perf-actions">
                <button v-for="g in links.get(c.id)" :key="g.key" :data-rule="g.rule"
                  :aria-label="actionLabel(g)" :title="actionLabel(g)" @click="emit('plan', g.key)">
                  <Wrench :size="15" aria-hidden="true" />{{ g.title }}<ChevronRight :size="15" aria-hidden="true" />
                </button>
              </div>
            </div>
            <div v-if="c.split" class="perf-plot">
              <progress :max="c.split.total" :value="c.split.part" :aria-label="c.split.label" />
              <div class="perf-split">{{ c.split.label }}<b>{{ num(c.split.part) }}</b></div>
              <div class="perf-split">其余<b>{{ num(c.split.total - c.split.part) }}</b></div>
            </div>
            <div v-else-if="c.layout" class="perf-plot">
              <svg class="perf-scale" viewBox="0 0 16384 1" preserveAspectRatio="none" aria-hidden="true">
                <rect :x="c.layout.start - 1" :width="c.layout.end - c.layout.start" height="1" fill="currentColor" />
              </svg>
              <div class="perf-split">内容至 {{ c.layout.left }}<b>列设置至 {{ c.layout.right }}</b></div>
            </div>
            <div v-else-if="c.paths?.length" class="perf-plot">
              <div v-for="p in c.paths" :key="p.from + p.to" class="perf-path">
                <div><small>{{ c.range ? '公式位置' : '输入位置' }}</small>{{ p.from }}</div>
                <ArrowRight :size="16" aria-hidden="true" />
                <div><small>{{ c.range ? '引用范围' : '公式示例' }}</small>{{ p.to }}</div>
              </div>
            </div>
            <div v-else-if="c.bars?.length" class="perf-plot">
              <small v-if="c.share">{{ c.share }}</small>
              <div v-for="row in c.bars" :key="row.index" class="perf-bar">
                <span :title="row.label">{{ row.label }}</span>
                <progress v-if="row.total" :value="row.value" :max="row.total" :aria-label="row.label" />
                <b>{{ num(row.value) }}</b>
              </div>
            </div>
          </div>
        </div>
      </article>
      <button class="perf-back" @click="emit('plan')">返回处理方案<ChevronRight :size="16" aria-hidden="true" /></button>
    </div>
  </section>
</template>

<style scoped>
/* §3.4.1: only the findings occupy the review column. */
.perf-actions button,.perf-back,.perf-clear{
  display:flex;align-items:center;justify-content:center;gap:5px;font-size:var(--text-sm);font-weight:500;min-height:var(--spacing-control)}
.performance{
  position:relative;--anchor-offset:20px;
  font-size:var(--text-sm);font-variant-numeric:tabular-nums;text-align:left}
.performance :is(button,svg){flex-shrink:0}
.performance :is(button,a):focus-visible{outline:2px solid var(--primary);outline-offset:2px}
.performance [data-grade=info]{--tone:var(--primary);--pale:var(--tint)}
.perf-projects article[data-grade=info]{border-left-color:color-mix(in srgb,var(--primary) 30%,var(--stroke))}
.perf-projects .size-bar{width:100%;text-align:left;border-radius:6px}
.size-bar:hover{color:var(--primary);text-decoration:underline;text-underline-offset:3px}
#size-details{display:flex;align-items:center;gap:5px;min-height:var(--spacing-control);font-weight:500;margin-top:6px;color:var(--primary)}
#size-details:hover{text-decoration:underline;text-underline-offset:3px}
/* Half the difference between the app (excluding scrollbars) and report widths
   is the left margin. Keep one gutter on either side of the floating links. */
.perf-margin{position:absolute;inset-block:0;right:calc(100% + var(--gutter));
  width:min(192px, 50cqw - 50% - 2 * var(--gutter));container:perf-margin / inline-size}
.perf-side{display:none;position:sticky;top:var(--anchor-offset);flex-direction:column;
  max-height:calc(100dvh - 2 * var(--anchor-offset));
  padding:6px;gap:2px;background:var(--surface);border-radius:8px;box-shadow:var(--panel-shadow)}
@container perf-margin (min-width:176px){
  .perf-side{display:flex}
}
.perf-links{position:relative;display:grid;gap:2px;overflow:auto}
.perf-side h2{font-weight:650;font-size:14px;padding:6px 8px 8px}
.perf-side a{display:flex;align-items:center;gap:7px;text-align:left;padding:5px 8px;
  min-height:32px;color:var(--tone);border-radius:var(--radius-control)}
.perf-side a[aria-current]{background:var(--pale);box-shadow:inset 2px 0 var(--tone);font-weight:650}
.perf-side a:focus-visible{outline-offset:-2px}
.perf-side a:hover,.perf-actions button:hover,.perf-back:hover{text-decoration:underline;text-underline-offset:3px}
.perf-projects{display:grid;grid-template-columns:minmax(0,1fr);gap:9px}
.perf-clear{justify-content:flex-start;color:var(--success);min-height:24px;padding:0 4px}
.perf-projects article{border-left:3px solid var(--tone);border-radius:8px;background:var(--surface);box-shadow:var(--panel-shadow)}
.perf-projects h3 button{display:flex;align-items:center;gap:8px;min-height:40px;padding:9px 14px;
  width:100%;font-size:15px;font-weight:600;text-align:left;border-radius:7px;scroll-margin-block-start:var(--anchor-offset)}
.perf-projects h3 button:hover{background:color-mix(in srgb,var(--hover) 35%,transparent)}
.perf-projects h3 button:focus-visible{outline-offset:-3px}
.perf-badge{display:flex;gap:4px;align-items:center;padding:2px 6px;color:var(--tone);background:var(--pale);
  border-radius:4px;font-size:12px;font-weight:500;flex-shrink:0}
.perf-badge svg{width:13px;height:13px}
.perf-projects h3 button small{margin-left:auto;max-width:35%;text-align:right}
.perf-projects small{color:var(--muted);font-weight:450;font-size:12px}
.perf-projects .fold{color:var(--muted)}
.perf-projects [aria-expanded=true] .fold{transform:rotate(180deg)}
.perf-projects article.quiet{background:var(--hover);border:0;box-shadow:none;
  display:flex;align-items:center;color:var(--muted)}
.perf-projects .quiet h3{flex:1}
.perf-projects .quiet h3 button{font-size:var(--text-sm);min-height:34px;padding-block:6px;font-weight:500}
.perf-projects .quiet .perf-badge{padding:0}
.perf-projects .quiet div[role=group]{max-width:45%;text-align:right;padding-right:14px}
.perf-finding{display:flex;gap:14px;align-items:center;padding:0 14px 12px;overflow-wrap:anywhere}
.perf-main,.perf-plot{flex:1;min-width:0}
.perf-main>b{display:flex;gap:6px;align-items:center;color:var(--tone);font-size:14px;font-weight:600}
.perf-main p,.perf-related{color:var(--muted);margin-top:4px;line-height:1.55}
.perf-main .perf-related strong{font-weight:600;color:var(--ink);margin-right:6px}
.perf-actions{display:flex;align-items:center;flex-wrap:wrap;gap:0 12px;margin-top:5px}
.perf-actions button{color:var(--primary);max-width:100%}
.perf-plot{container-type:inline-size;border-left:1px solid var(--line);padding:4px 0 4px 16px}
.perf-plot b{font-weight:600}
.perf-plot progress,.perf-scale{display:block;width:100%;appearance:none;height:7px;border:0;
  border-radius:3px;background:var(--hover);color:var(--tone);overflow:hidden}
.perf-plot progress::-webkit-progress-bar{background:var(--hover)}
.perf-plot progress::-webkit-progress-value{background:var(--tone);border-radius:4px}
.perf-plot progress::-moz-progress-bar{background:var(--tone)}
.perf-split{display:flex;justify-content:space-between;gap:10px;margin-top:10px}
.perf-bar{display:grid;grid-template-columns:minmax(60px,1fr) minmax(40px,1.5fr) 82px;
  gap:8px;min-height:var(--spacing-control);align-items:center}
.perf-bar span{overflow-wrap:anywhere;line-height:1.35;padding-block:4px}
.perf-bar b{grid-column:3;text-align:right}
.perf-path{display:grid;grid-template-columns:1fr 16px 1fr;align-items:center;gap:8px;
  text-align:center;color:var(--tone);font-weight:600}
.perf-path+.perf-path{margin-top:6px}
.perf-path div{border-radius:var(--radius-control);padding:6px;background:var(--pale)}
.perf-path small{display:block;margin-bottom:2px}
.perf-back{color:var(--primary);justify-self:start;padding:4px}
@media(max-width:640px){
  .perf-finding{display:block;padding:0 10px 11px}
  .perf-projects h3 button{padding:8px 10px;gap:6px;font-size:14px}
  .perf-projects .quiet h3 button{padding-right:4px}
  .perf-projects .quiet div[role=group]{padding-right:10px}
  .perf-plot{border-left:none;border-top:1px solid var(--line);padding:12px 0 0;margin-top:12px}
  .perf-badge{padding:2px 4px}
  .perf-actions button,#size-details{min-height:34px}
}
@media(pointer:coarse){
  .perf-actions button,#size-details,.perf-back,.perf-side a{min-height:42px}
}
@container (max-width:416px){
  /* A shared prefix is common for month or department tabs. Keep names visible. */
  .perf-bar{grid-template-columns:minmax(0,1fr) auto;gap:4px 10px;margin-top:8px;min-height:0}
  .perf-bar span{padding:0}
  .perf-bar b{grid-column:2;grid-row:1}
  .perf-bar progress{grid-column:1/-1;grid-row:2}
}
</style>
