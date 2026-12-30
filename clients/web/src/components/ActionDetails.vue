<script setup lang="ts">
import type { Action, Display } from "@xlfix/sdk"
import { computed, ref, shallowRef, watch } from "vue"
import { ChevronLeft, ChevronRight, Search, TriangleAlert } from "@lucide/vue"
import { Checkbox } from "@/components/ui/checkbox"
import { Button } from "@/components/ui/button"
import { details, num, quantity, type Decision } from "@/presentation"
import ActionGoals from "./ActionGoals.vue"
import Modal from "./Modal.vue"

const props = defineProps<{ group: Decision; display: Display; selected?: Set<string> }>()
const emit = defineEmits<{ dismiss: []; apply: [actions: Action[], ids: Set<string>, singles?: boolean] }>()
const { group: g } = props
const editable = !!props.selected
const names = g.nameOptions
const singles = ref(names?.singles)
const actions = computed(() => {
  if (!names) return g.actions
  const action = singles.value ? names.expanded : names.regular
  return action ? [action] : []
})
const rows = computed(() => details({ ...g, actions: actions.value }, props.display))
const candidates = names ? [names.regular, names.expanded] : g.actions
const draft = shallowRef(new Set(candidates.flatMap(a => a && props.selected?.has(a.id) ? [a.id] : [])))
const query = ref("")
const excluded = ref(false)
const technical = ref(false)
const list = ref<HTMLElement>()
const search = ref<HTMLInputElement>()
const page = ref(0)
const perPage = 24
const pages = computed(() => Math.ceil(matches.value.length / perPage))
const matches = computed(() => {
  const q = query.value.trim().toLowerCase()
  return rows.value.filter(r => (!excluded.value || !draft.value.has(r.a.id)) && (!q || r.search.includes(q)))
})
const filtered = computed(() => excluded.value || !!query.value.trim())
const visible = computed(() => matches.value.slice(page.value * perPage, (page.value + 1) * perPage))
const all = computed(() => matches.value.every(r => draft.value.has(r.a.id)))
const chosen = computed(() => actions.value.filter(a => draft.value.has(a.id)))
const selectedCount = computed(() => chosen.value.reduce((n, a) => n + a.count, 0))

watch([query, excluded], () => { page.value = 0; list.value?.scrollTo(0, 0) })
watch(pages, n => page.value = Math.max(0, Math.min(page.value, n - 1)))
watch(page, () => list.value?.scrollTo(0, 0))
function clearFilters() {
  query.value = ""
  excluded.value = false
  search.value?.focus()
}
function change(ids: string[], on: boolean) {
  const next = new Set(draft.value)
  for (const id of ids) {
    if (on) next.add(id)
    else next.delete(id)
  }
  draft.value = next
}
</script>

<template>
  <Modal id="action-detail" :title="g.title" @dismiss="emit('dismiss')">
    <template #header>
      <ActionGoals :goals="g.goals" />
      <p class="detail-impact">{{ g.impact }}{{ g.check }}</p>
      <p v-if="g.rule === 'compact-links'" class="muted text-sm mt-1">只处理本地缓存中为空且未发现直接引用的记录，不访问外部文件。</p>
      <p v-if="g.rule === 'blank-styles'" class="muted text-sm mt-1">下列范围也包含未改动的单元格。</p>
      <p v-if="g.granularity === 'workbook' && editable" class="muted text-sm mt-1">这项操作按整份工作簿选择。</p>
      <p v-if="editable && g.warning" class="detail-warning warning">
        <TriangleAlert :size="16" aria-hidden="true" /><span>{{ g.warning }}</span>
      </p>
      <div v-if="rows.length > 1" class="detail-search">
        <label class="search-box"><Search :size="16" />
          <input ref="search" type="search" v-model="query" aria-label="搜索对象" placeholder="名称、编号或位置" />
        </label>
        <label v-if="editable" class="inline-option"><Checkbox v-model="excluded" id="excluded" />仅看已排除</label>
      </div>
      <div class="detail-tools">
        <div v-if="editable && names" class="inline-option">
          <Checkbox id="singles" :model-value="singles" @update:model-value="singles = $event === true" />
          <label for="singles">检查单字符失效名称</label>
        </div>
        <label v-if="rows.length" class="inline-option"><Checkbox v-model="technical" id="technical" />显示技术详情</label>
        <Button v-if="editable && rows.length > 1 && matches.length" variant="link" size="sm"
          id="select-matches" @click="change(matches.map(r => r.a.id), !all)">
          {{ all ? '取消选择' : '选中' }}{{ filtered ? '匹配的' : '全部' }} {{ quantity(matches.length, g.objectUnit) }}
        </Button>
      </div>
    </template>
    <div ref="list" class="modal-list">
      <ul v-if="visible.length">
        <li v-for="{ a, title, range } in visible" :key="a.id" class="detail-row">
          <Checkbox v-if="editable" :id="a.id" :model-value="draft.has(a.id)"
            @update:model-value="change([a.id], $event === true)" />
          <div class="min-w-0 grow">
            <label class="detail-label" :for="editable ? a.id : undefined">
              <span class="font-medium break-anywhere"><bdi>{{ title }}</bdi></span>
              <span class="muted text-sm tabular-nums">{{ quantity(a.count, g.unit) }}</span>
            </label>
            <p v-if="range" class="muted text-sm mt-1">{{ range }}</p>
            <div v-if="technical" class="technical">
              <bdi>{{ a.object }}</bdi>
              <p>{{ a.effect }}</p>
            </div>
          </div>
        </li>
      </ul>
      <p v-else-if="names && !rows.length" class="muted text-center py-7 text-sm" role="status">勾选后可查看 {{ num(names.expanded.count) }} 个单字符失效名称。</p>
      <div v-else class="text-center py-6">
        <p class="muted text-sm" role="status">{{ excluded && !query ? '没有已排除的对象' : '没有匹配的对象' }}</p>
        <Button v-if="filtered" variant="link" size="sm" @click="clearFilters">清除筛选</Button>
      </div>
    </div>
    <template #footer>
      <nav v-if="pages > 1" class="pager" aria-label="明细分页">
        <Button variant="ghost" size="icon-sm" aria-label="上一页" :disabled="!page" @click="page--"><ChevronLeft /></Button>
        <span class="text-sm tabular-nums">{{ num(page + 1) }} / {{ num(pages) }}</span>
        <Button variant="ghost" size="icon-sm" aria-label="下一页" :disabled="page + 1 >= pages" @click="page++"><ChevronRight /></Button>
      </nav>
      <div class="modal-actions">
        <div class="text-sm tabular-nums" role="status">
          <strong v-if="g.granularity !== 'workbook'">{{ editable ? '已选 ' + num(chosen.length) + ' / ' : '已处理 ' }}{{ quantity(rows.length, g.objectUnit) }}</strong>
          <strong v-else>{{ editable ? (chosen.length ? '已选中' : '未选中') : '已处理' }}</strong>
          <p class="muted text-xs mt-1">{{ editable && !chosen.length ? '此项不会执行' : quantity(editable ? selectedCount : g.count, g.unit) }}</p>
        </div>
        <div class="flex items-center gap-2">
          <Button variant="ghost" @click="emit('dismiss')">{{ editable ? '取消' : '关闭' }}</Button>
          <Button v-if="editable" id="apply-details" @click="emit('apply', actions, draft, singles)">完成</Button>
        </div>
      </div>
    </template>
  </Modal>
</template>
