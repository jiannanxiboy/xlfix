<script setup lang="ts">
import { computed, ref } from "vue"
import { ArrowLeft, ChevronDown, ChevronLeft, ChevronRight, FileBox, Image, Info, Layers,
  Sheet, Wrench } from "@lucide/vue"
import { anchor, labels, location, percent, type Allocation, type StorageReport } from "@/storage"
import { size } from "@/text"
import { num, type Decision } from "@/presentation"

const props = defineProps<{report: StorageReport; initial: number; groups: Decision[]}>()
defineEmits<{back: []; plan: [key: string]}>()
const mode = ref<"sheets" | "kinds">("sheets")
const bySheet = computed(() => mode.value === "sheets")
const rows = computed(() => props.report[mode.value])
const selected = ref(props.initial)
const current = computed(() => rows.value[selected.value]!)
const expanded = ref(-1)
const more = ref(false)
const pageSize = 6
const offset = computed(() => Math.floor(selected.value / pageSize) * pageSize)
const limit = ref(pageSize)
const shown = computed(() => {
  let start = 0
  return rows.value.slice(offset.value, offset.value + pageSize).map((row,i) => {
    const share = row.bytes * 100 / props.report.total
    const item = {row, i, start, share}
    start += share
    return item
  })
})
function choose(i: number) {
  selected.value = i
  expanded.value = -1
  limit.value = pageSize
}
function switchMode(key: typeof mode.value) {
  if (mode.value !== key) {
    mode.value = key
    choose(0)
  }
}
function label(item: Allocation) {
  return bySheet.value ? labels[item.kind] : item.sheet
}
function icon(a: Allocation) {
  if (!bySheet.value) return a.index ? Sheet : Layers
  return a.kind === "image" ? Image : a.kind === "cells" ? Sheet : a.kind === "embedded" ? FileBox : Layers
}
function action(a: Allocation) {
  return props.groups.find(g => g.scope === "optimize" && (
    (a.kind === "cells" && g.rule === "blank-styles" && g.actions.some(x => x.count > 0 && x.object === a.source?.path)) ||
    (a.kind === "links" && g.rule === "compact-links" && g.actions.some(x => x.count > 0 && x.object.startsWith("xl/externalLinks/")))
  ))
}
const notes = {
  cells: "数据、公式和空白格式一起压缩。范围用于定位，无法精确分摊到单个区域。",
  image: "按图片文件计数，重复引用只计一次。位置为可识别的图片左上角。可在 Excel 副本中检查原图分辨率。",
  embedded: "请在 Excel 中核对嵌入的文件或对象，确认是否仍需随工作簿保存。",
  cache: "多张数据透视表可能共用同一份源数据缓存。",
  links: "包含保存在当前工作簿中的外链信息和缓存，不含外部文件本身。",
  strings: "工作表通过编号引用这些文本，重复内容只计算一次。",
  styles: "工作簿统一保存的格式定义。单元格使用格式的记录计入工作表。",
  other: "文件头、压缩目录、关系信息和其他未单列的内容。"
}
const visible = computed(() => current.value.items.slice(0,limit.value).map(a => ({
  a, link: action(a), note: Object.hasOwn(notes,a.kind) ? notes[a.kind as keyof typeof notes] : ""
})))
const hover = ref<number>()
const center = computed(() => hover.value == null ? undefined : rows.value[hover.value])
</script>

<template>
  <div class="storage" @mouseleave="hover = undefined">
    <div class="toolbar">
      <button type="button" class="link" @click="$emit('back')"><ArrowLeft :size="16" />返回体积摘要</button>
      <button type="button" class="method" :aria-expanded="more" aria-controls="storage-method" @click="more = !more">
        <Info :size="15" />统计口径
      </button>
    </div>
    <p v-show="more" id="storage-method" class="note">
      按原文件压缩后的字节统计，两种视图不能相加。工作表包含自身记录及能确认专属的图片、图表等。
      工作簿级、共享和未能确定归属的内容计入公共项。占用量不等于可节省的空间。
    </p>
    <p class="finding" aria-live="polite"><b>{{ current.name }}</b> 占文档体积的
      <strong>{{ percent(current.bytes,report.total) }}</strong>，主要来自{{ label(current.items[0]!) }}（{{ size(current.items[0]!.bytes) }}）。</p>
    <div class="modes" role="group" aria-label="体积统计维度">
      <button type="button" :aria-pressed="bySheet" @click="switchMode('sheets')">按工作表</button>
      <button type="button" :aria-pressed="!bySheet" @click="switchMode('kinds')">按内容类型</button>
    </div>
    <div class="breakdown">
      <div class="plot" aria-hidden="true">
        <svg class="storage-ring" viewBox="0 0 200 200" fill="none">
          <circle cx="100" cy="100" r="84" stroke="var(--hover)" />
          <circle v-for="{row,i,start,share} in shown" :key="i" cx="100" cy="100" r="84"
            pathLength="100" :class="'color'+i" stroke="var(--swatch)" transform="rotate(-90 100 100)"
            :stroke-dasharray="(share - (share===100 ? 0 : Math.min(.5,share*.1))) + ' 100'" :stroke-dashoffset="-start"
            :opacity="center && center !== row ? .4 : 1" @mouseenter="hover = offset+i" @mouseleave="hover = undefined"
            @click="choose(offset+i)" />
        </svg>
        <div class="center"><b>{{ size(center?.bytes ?? report.total) }}</b><span>{{ center?.name ?? '文档体积' }}</span></div>
        <div class="strip">
          <span v-for="{i,share} in shown" :key="i" :class="'color'+i" :style="{width: share+'%'}" />
        </div>
        <small v-if="rows.length > pageSize">灰色为其余 {{ num(rows.length - shown.length) }} 项</small>
      </div>
      <div class="ranking">
        <div class="columns head">
          <span>{{ bySheet ? '工作表' : '内容类型' }}</span><span class="source">{{ bySheet ? '主要内容' : '主要来源' }}</span>
          <span>体积 ↓</span><span>占比</span>
        </div>
        <button v-for="{i,row} in shown" :key="i" type="button" class="columns entry"
          :class="'color'+i" :style="{'--order': i*2+1}" :aria-pressed="selected === offset+i"
          aria-controls="allocation" :data-bytes="row.bytes"
          @mouseenter="hover = offset+i" @mouseleave="hover = undefined" @click="choose(offset+i)">
          <span class="name"><i />{{ row.name }}</span><span class="source">{{ label(row.items[0]!) }}</span>
          <b>{{ size(row.bytes) }}</b><span>{{ percent(row.bytes, report.total) }}</span><ChevronDown :size="15" />
        </button>
        <div v-if="rows.length > pageSize" class="paging">
          <button type="button" aria-label="上一页" :disabled="!offset" @click="choose(offset-pageSize)"><ChevronLeft :size="16" /></button>
          {{ offset + 1 }}–{{ offset + shown.length }} / {{ num(rows.length) }}
          <button type="button" aria-label="下一页" :disabled="offset+pageSize >= rows.length" @click="choose(offset+pageSize)"><ChevronRight :size="16" /></button>
        </div>
      </div>
      <section id="allocation" :style="{'--order': (selected-offset)*2+2}" aria-label="占用明细">
        <h4 :class="'name color'+(selected-offset)"><i />{{ current.name }} · 占用明细</h4>
        <div v-for="({a,link,note},i) in visible" :key="i">
          <button type="button" class="item" :aria-expanded="i===expanded" :aria-controls="i===expanded ? 'evidence-'+i : undefined"
            @click="expanded = i===expanded ? -1 : i">
            <span class="name"><component :is="icon(a)" :size="16" />{{ label(a) }}</span>
            <span class="where">{{ location(a) }}</span><b>{{ size(a.bytes) }}</b><ChevronDown :size="15" />
          </button>
          <div v-if="i===expanded" class="note" :id="'evidence-'+i">
            <p v-if="a.kind==='cells' && a.source?.coverage==='full'">{{ num(a.source.styled_empty) }} 个带格式空白格 · {{ num(a.source.formulas) }} 个公式格</p>
            <p v-else-if="a.kind==='cells'">仅统计工作表体积，内容范围未完整评估。</p>
            <template v-if="a.kind === 'image' || a.kind === 'embedded'">
              <div v-for="(part,n) in a.parts.slice(0,3)" :key="n" class="object">
                <span>{{ labels[a.kind] }} {{ n+1 }} · {{ anchor(part) || '未确定位置' }}</span><b>{{ size(part.compressed) }}</b>
              </div>
              <div v-if="a.parts.length>3" class="object">
                其余 {{ num(a.parts.length-3) }} 项<b>{{ size(a.parts.slice(3).reduce((v,p)=>v+p.compressed,0)) }}</b>
              </div>
            </template>
            <p>{{ note || (num(a.parts.length) + ' 个部件，最大单项 ' + size(a.parts[0]!.compressed)) }}</p>
            <button v-if="link" type="button" class="link" :aria-label="'前往处理方案中的'+link.title" :data-rule="link.rule" @click="$emit('plan',link.key)">
              <Wrench :size="15" />{{ link.title }}<ChevronRight :size="15" />
            </button>
          </div>
        </div>
        <button v-if="current.items.length > limit" type="button" class="link" @click="limit+=pageSize">查看更多（剩余 {{ current.items.length-limit }} 项）</button>
      </section>
    </div>
  </div>
</template>

<style scoped>
.storage{padding:0 14px 14px;container-type:inline-size;overflow-wrap:anywhere}
.storage svg{flex:none}
button{display:flex;gap:6px;align-items:center;min-height:var(--spacing-control);border-radius:var(--radius-control);text-align:left}
button:focus-visible{outline:2px solid var(--primary);outline-offset:2px}
button:hover:not(:disabled),.link,.finding strong{color:var(--primary)}
button:disabled{opacity:.4;cursor:default}
.toolbar,.paging,.object,.modes,.name{display:flex;align-items:center;gap:8px}
.toolbar,.object{justify-content:space-between}
.toolbar,.modes{flex-wrap:wrap}
.method,.note,.source,.head,.where,.paging,.center span,.plot small{font-size:12px;color:var(--muted)}
.link,.name,b,.finding strong{font-weight:600}
.link:hover{text-decoration:underline;text-underline-offset:3px}
.finding{margin-top:6px;color:var(--muted);line-height:1.65}
.finding b,.object,.note p:first-child:not(:only-child){color:var(--ink)}
.modes{margin:9px 0 11px;gap:18px;color:var(--muted);border-bottom:1px solid var(--line)}
.modes button{border-radius:0;min-height:32px}
.modes [aria-pressed=true]{color:var(--primary);font-weight:600;box-shadow:0 2px var(--primary)}
.breakdown{display:grid;grid-template-columns:30% minmax(0,1fr);gap:16px 20px;align-items:center}
.color0{--swatch:light-dark(#079968,#49d7a1)}
.color1{--swatch:light-dark(#5289cd,#7faeef)}
.color2{--swatch:light-dark(#9980d1,#c19bff)}
.color3{--swatch:light-dark(#e6a24b,#ffca88)}
.color4{--swatch:light-dark(#47b5bc,#64d8da)}
.color5{--swatch:#9aafb5}
.plot{display:grid;place-items:center;text-align:center;gap:8px}
.storage-ring,.center{grid-area:1/1}
.storage-ring{width:min(100%,204px);height:auto;stroke-width:26}
.storage-ring circle[class]{cursor:pointer}
.center{pointer-events:none;max-width:58%;display:grid;gap:3px;line-height:1.25}
.center b{font-size:clamp(16px,3cqw,22px)}
.center span{display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.strip{display:none}
.columns{display:grid;width:100%;grid-template-columns:minmax(0,1.1fr) minmax(0,1fr) 85px 54px 16px;gap:8px;
  align-items:center;text-align:right;padding:6px 8px}
.columns :is(span:first-child,.source){text-align:left}
.columns b,.item b,.object b{white-space:nowrap;text-align:right}
.name{min-width:0}
.name i,.strip span{background:var(--swatch)}
.name i{width:10px;height:10px;flex:none;border-radius:3px}
.entry,.item{min-height:33px;padding-block:4px}
.entry:hover{background:var(--canvas)}
.entry[aria-pressed=true]{color:var(--primary);background:var(--tint)}
.entry[aria-pressed=false] svg{transform:rotate(-90deg)}
.paging{justify-content:center;order:20}
.paging button{width:30px;justify-content:center}
#allocation{grid-column:1/-1;background:var(--canvas);border-radius:7px;padding:10px 12px 7px}
h4{margin-bottom:6px;font-size:14px}
.item{display:grid;width:100%;grid-template-columns:minmax(120px,1fr) minmax(0,2.4fr) 86px 16px;gap:10px}
.item .name{font-weight:500}
.item[aria-expanded=true]{color:var(--primary)}
.item[aria-expanded=true]>svg{transform:rotate(180deg)}
.note{border-radius:6px;line-height:1.7;padding:8px 11px;margin-bottom:8px;background:var(--canvas)}
.note p+p,.object+p{margin-top:4px}
#allocation .note{background:var(--surface)}
.object{min-height:30px}
@container (max-width:610px){
  .breakdown{display:flex;flex-direction:column;align-items:stretch;gap:0}
  .ranking{display:contents}
  .plot{display:block;margin-bottom:8px}
  .storage-ring,.center,h4.name{display:none}
  .strip{display:flex;width:100%;background:var(--hover);border-radius:6px;height:14px;overflow:hidden}
  .entry,#allocation{order:var(--order)}
  #allocation{margin:4px 0}
  .item{grid-template-columns:minmax(0,1fr) auto 16px;gap:2px 6px}
  .where{grid-row:2;grid-column:1/-1}
}
@container (max-width:425px){
  .columns{grid-template-columns:minmax(0,1fr) 74px 48px 14px;gap:3px;padding-inline:3px}
  .source{display:none}
  .name{gap:5px}
  .name i{width:8px;height:8px}
}
@media(max-width:640px){
  .storage{padding:0 10px 11px}
  button{min-height:34px}
}
@media(pointer:coarse){
  .storage button,.modes button{min-height:42px}
  .paging button{width:44px;min-height:44px}
}
</style>
