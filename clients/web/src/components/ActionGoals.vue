<script setup lang="ts">
import { FileCheck, Gauge, Minimize2, PaintRoller, Zap } from "@lucide/vue"
import type { Goal } from "@xlfix/sdk"
import { goalDescriptions, goalNames } from "@/text"
import IconHint from "./IconHint.vue"

defineProps<{ goals: Goal[] }>()
const icons = {
  recovery: FileCheck, startup: Zap, style: PaintRoller, runtime: Gauge, size: Minimize2
} satisfies Record<Goal, typeof FileCheck>
</script>

<template>
  <span v-if="goals.length" class="goal-labels">
    <IconHint v-for="goal in goals" :key="goal" as="span" class="goal-hint" role="img"
      tabindex="0" lang="en" :label="goalNames[goal]">
      <span :data-goal="goal">
        <component :is="icons[goal]" :size="12" aria-hidden="true" />
        {{ goalNames[goal] }}
      </span>
      <template #tip>{{ goalDescriptions[goal] }}</template>
    </IconHint>
  </span>
</template>
