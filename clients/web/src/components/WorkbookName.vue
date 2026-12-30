<script setup lang="ts">
import { ref } from "vue"
import { useResizeObserver } from "@vueuse/core"
import { ChevronDown } from "@lucide/vue"

defineProps<{ name: string }>()
const text = ref<HTMLElement>()
const clipped = ref(false)
const expanded = ref(false)

// While expanded, a wider window can make the entire name fit in two lines again.
useResizeObserver(text, () => {
  const el = text.value
  if (!el) return
  const limit = expanded.value ? 2 * parseFloat(getComputedStyle(el).lineHeight) : el.clientHeight
  clipped.value = el.scrollHeight > limit + 1
  if (!clipped.value) expanded.value = false
})
</script>

<template>
  <span class="workbook-name" :class="{ expanded }">
    <bdi ref="text">{{ name }}</bdi>
    <button v-if="clipped" type="button" :aria-expanded="expanded"
      :aria-label="expanded ? '收起文件名' : '显示完整文件名'" @click="expanded = !expanded">
      <ChevronDown :size="16" aria-hidden="true" />
    </button>
  </span>
</template>
