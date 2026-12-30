<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue"
import { X } from "@lucide/vue"
import { Button } from "@/components/ui/button"

defineProps<{ title: string; headingId?: string; closeLabel?: string }>()
const emit = defineEmits<{ dismiss: [] }>()
const dialog = ref<HTMLDialogElement>()
onMounted(() => dialog.value!.showModal())
onBeforeUnmount(() => dialog.value?.close())
</script>

<template>
  <dialog ref="dialog" class="sheet-dialog" :aria-label="title"
    @cancel.prevent="emit('dismiss')" @click.self="emit('dismiss')">
    <div class="modal-shell">
      <header class="modal-head">
        <div class="flex items-center justify-between gap-2">
          <h2 :id="headingId" class="text-xl font-semibold">{{ title }}</h2>
          <Button variant="ghost" size="icon" :aria-label="closeLabel ?? '关闭'" @click="emit('dismiss')"><X /></Button>
        </div>
        <slot name="header" />
      </header>
      <slot />
      <footer v-if="$slots.footer" class="modal-footer"><slot name="footer" /></footer>
    </div>
  </dialog>
</template>
