<script setup lang="ts">
import { onBeforeUnmount, ref, useId } from "vue"
import { useEventListener } from "@vueuse/core"

defineOptions({ inheritAttrs: false })
const { as = "button" } = defineProps<{ label: string; as?: "button" | "span" | "a" }>()
const id = useId()
const trigger = ref<HTMLElement>()
const tip = ref<HTMLElement>()
let timer: number | undefined

function keep() {
  window.clearTimeout(timer)
}
function hide() {
  keep()
  tip.value?.hidePopover()
}
function show() {
  keep()
  const bubble = tip.value!
  const anchor = trigger.value!
  const rect = anchor.getBoundingClientRect()
  // Keep adjacent targets reachable when a group wraps onto multiple lines.
  const group = anchor.closest("[data-hint-group]")?.getBoundingClientRect() ?? rect
  bubble.showPopover()
  const x = rect.left + (rect.width - bubble.offsetWidth) / 2
  const above = group.top - bubble.offsetHeight - 5
  const below = group.bottom + 5
  const nearerBottom = rect.top - group.top > group.bottom - rect.bottom
  const fitsBelow = below + bubble.offsetHeight <= window.innerHeight - 8
  bubble.style.left = Math.max(10, Math.min(x, document.body.clientWidth - bubble.offsetWidth - 10)) + "px"
  bubble.style.top = (above < 8 || (nearerBottom && fitsBelow) ? below : above) + "px"
}
function enter(event: PointerEvent) {
  if (event.pointerType === "touch") return
  keep()
  timer = window.setTimeout(show, 320)
}
function leave() {
  keep()
  timer = window.setTimeout(hide, 140)
}
useEventListener(window, "scroll", hide, { passive: true })
useEventListener(window, "resize", hide)
onBeforeUnmount(hide)
</script>

<template>
  <component :is="as" ref="trigger" :type="as === 'button' ? 'button' : undefined"
    v-bind="$attrs" :aria-label="label" :aria-describedby="$slots.tip ? id : undefined"
    @pointerenter="enter" @pointerleave="leave" @click="hide"
    @focus="trigger?.matches(':focus-visible') && show()" @blur="hide">
    <slot />
  </component>
  <span ref="tip" :id="id" popover="auto" role="tooltip" class="icon-tip"
    @pointerenter="keep" @pointerleave="leave" @click.prevent><slot name="tip">{{ label }}</slot></span>
</template>
