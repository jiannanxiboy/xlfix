<script setup lang="ts">
import { Copy, FileText } from "@lucide/vue"
import { Button } from "@/components/ui/button"

defineProps<{ copyable: boolean }>()
defineEmits<{ open: []; copy: [] }>()
</script>

<template>
  <div class="log-actions">
    <Button class="view-log" size="sm" variant="ghost" aria-haspopup="dialog" @click="$emit('open')">
      <FileText />查看日志
    </Button>
    <Button v-if="copyable" class="copy-log" size="sm" variant="outline" @click="$emit('copy')">
      <Copy />复制日志
    </Button>
  </div>
</template>
