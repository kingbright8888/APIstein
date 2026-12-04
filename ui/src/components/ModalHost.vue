<script setup lang="ts">
import { useApp } from '../stores/app'
import CmdPalette from '../modals/CmdPalette.vue'
import CurlModal from '../modals/CurlModal.vue'
import Annotator from '../modals/Annotator.vue'
const app = useApp()
</script>
<template>
  <CmdPalette v-if="app.modal?.name === 'cmd'" @close="app.closeModal()" />
  <CurlModal v-else-if="app.modal?.name === 'curl'" @close="app.closeModal()" />
  <Annotator v-else-if="app.modal?.name === 'annotator'" @close="app.closeModal()" />
</template>