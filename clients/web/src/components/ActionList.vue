<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from "vue"
import { ChevronRight, TriangleAlert } from "@lucide/vue"
import type { Action, Display } from "@xlfix/sdk"
import { Checkbox } from "@/components/ui/checkbox"
import { extent, sections, type Decision } from "@/presentation"
import ActionDetails from "./ActionDetails.vue"
import ActionGoals from "./ActionGoals.vue"
import IconHint from "./IconHint.vue"

const props = defineProps<{ groups: Decision[]; display: Display; selected?: Set<string>; noRepairs?: boolean }>()
const emit = defineEmits<{ select: [actions: Action[], choice: boolean | Set<string>, singles?: boolean] }>()
const active = shallowRef<Decision>()
const rows = useTemplateRef<HTMLLIElement[]>("rows")
function focusGroup(key: string) {
  // A rule can have several groups. Focus the exact row without activating its controls.
  const row = rows.value?.find(el => el.dataset.key === key)
  if (!row) return false
  row.focus({ preventScroll: true })
  row.scrollIntoView({ block: "nearest" })
  return true
}
defineExpose({ focusGroup })

function checkedState(count: number, total: number) {
  return !count ? false : count === total ? true : "indeterminate" as const
}
const blocks = computed(() => {
  const selected = props.selected
  const names = selected ? sections : [""]
  return names.flatMap(name => {
    const items = name ? props.groups.filter(g => g.section === name) : props.groups
    if (!items.length) return []
    let count = 0
    const rows = items.map(g => {
      const n = selected ? g.actions.reduce((sum, a) => sum + Number(selected.has(a.id)), 0) : g.actions.length
      count += n
      return { g, checked: checkedState(n, g.actions.length), range: extent(g, n) }
    })
    const total = items.reduce((sum, g) => sum + g.actions.length, 0)
    const caption = props.noRepairs && name === "建议优化" ? "未发现已知的打开或样式问题" : ""
    return [{ name, caption, rows, batch: items.filter(g => g.actions.length).length > 1, checked: checkedState(count, total) }]
  })
})
function apply(actions: Action[], ids: Set<string>, singles?: boolean) {
  emit("select", actions, ids, singles)
  active.value = undefined
}
</script>

<template>
  <section v-for="block in blocks" :key="block.name" class="decision-block" :data-section="block.name"
    :aria-labelledby="block.name ? 'heading-' + block.name : undefined">
    <header v-if="block.name" class="decision-heading">
      <h2 :id="'heading-' + block.name">{{ block.name }}</h2>
      <span v-if="block.caption" class="muted text-sm">{{ block.caption }}</span>
      <div v-if="block.batch" class="section-toggle">
        <Checkbox :id="'all-' + block.name" :aria-label="'全选' + block.name" :model-value="block.checked"
          @update:model-value="emit('select', block.rows.flatMap(row => row.g.actions), $event === true)" />
        <label :for="'all-' + block.name">全选</label>
      </div>
    </header>
    <ul class="decision-list">
      <li v-for="{ g, checked, range } in block.rows" :key="g.key" ref="rows" class="decision-row"
        :data-rule="g.rule" :data-key="g.key" :tabindex="selected ? -1 : undefined">
        <component :is="selected ? 'label' : 'div'" class="decision-choice">
          <Checkbox v-if="selected" :aria-label="'选择' + g.title" :model-value="checked" :disabled="!g.actions.length"
            @update:model-value="emit('select', g.actions, $event === true)" />
          <span class="decision-title" data-hint-group>
            <span class="decision-name">{{ g.title }}</span>
            <ActionGoals :goals="g.goals" />
          </span>
        </component>
        <div class="decision-info">
          <IconHint v-if="selected && g.warning" class="risk-hint" :label="'查看' + g.title + '风险和明细'"
            aria-haspopup="dialog" @click="active = g">
            <TriangleAlert class="risk-icon" :size="17" aria-hidden="true" />
            <template #tip><span class="risk-tip">{{ g.warning }}</span></template>
          </IconHint>
          <IconHint class="decision-detail" :label="'查看' + g.title + '明细，' + range" aria-haspopup="dialog" @click="active = g">
            <span class="decision-count">{{ range }}</span>
            <ChevronRight class="detail-arrow" :size="16" aria-hidden="true" />
            <template #tip>查看明细</template>
          </IconHint>
        </div>
      </li>
    </ul>
  </section>
  <ActionDetails v-if="active" :group="active" :display="display" :selected="selected"
    @dismiss="active = undefined" @apply="apply" />
</template>
