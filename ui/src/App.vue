<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { useApp } from './stores/app'
import { useWorkspace } from './stores/workspace'
import { useAgent } from './stores/agent'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { t as tr } from './i18n'
import TopBar from './components/TopBar.vue'
import ActivityBar from './components/ActivityBar.vue'
import StatusBar from './components/StatusBar.vue'
import ApiSideBar from './components/ApiSideBar.vue'
import MockSideBar from './components/MockSideBar.vue'
import CopilotDrawer from './components/CopilotDrawer.vue'
import ModalHost from './components/ModalHost.vue'
import AgentView from './views/AgentView.vue'
import ApiView from './views/ApiView.vue'
import MockView from './views/MockView.vue'
import HistoryView from './views/HistoryView.vue'
import MonitorView from './views/MonitorView.vue'
import SettingsView from './views/SettingsView.vue'

const app = useApp()
const ws = useWorkspace()
const ag = useAgent()
let unlistenDrop: (() => void) | undefined
const ready = ref(false)
const bootError = ref('')

function onKey(e: KeyboardEvent) {
  const k = e.key.toLowerCase()
  if (e.ctrlKey && !e.shiftKey && k === 'k') { e.preventDefault(); app.openModal('cmd') }
  else if (e.ctrlKey && !e.shiftKey && k === 'i') { e.preventDefault(); app.aiOpen = !app.aiOpen }
  else if (e.ctrlKey && e.shiftKey && k === 'a') { e.preventDefault(); app.openModal('annotator') }
  else if (e.altKey && e.key === 'ArrowLeft') { e.preventDefault(); app.back() }
  else if (e.altKey && e.key === 'ArrowRight') { e.preventDefault(); app.forward() }
}
onMounted(async () => {
  window.addEventListener('keydown', onKey)
  // FR-01: native drag and drop of directories and files (WebView2 hides real paths from DOM events)
  try {
    unlistenDrop = await getCurrentWebview().onDragDropEvent((ev) => {
      const e = ev.payload
      if (e.type === 'enter' || e.type === 'over') app.dragging = true
      else if (e.type === 'leave') app.dragging = false
      else if (e.type === 'drop') {
        app.dragging = false
        if (ready.value) void ag.ingestDrop(e.paths)
      }
    })
  } catch {
    /* not running inside Tauri (plain browser) */
  }
  try {
    await ws.boot()
    ready.value = true
  } catch (e: any) {
    bootError.value = e.message
  }
})
onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKey)
  unlistenDrop?.()
})
</script>

<template>
  <div class="app-shell" data-testid="app-shell">
    <TopBar />
    <div class="workspace-body">
      <ActivityBar />
      <ApiSideBar v-if="ready && app.nav.view === 'apis' && !app.nav.folderId || ready && app.nav.view === 'apis' && app.nav.folderId" />
      <MockSideBar v-else-if="ready && app.nav.view === 'mock'" />
      <main v-if="ready" style="flex: 1; min-width: 0; display: flex" data-testid="main-canvas">
        <AgentView v-if="app.nav.view === 'agent'" />
        <ApiView v-else-if="app.nav.view === 'apis'" />
        <MockView v-else-if="app.nav.view === 'mock'" />
        <HistoryView v-else-if="app.nav.view === 'history'" :key="app.nav.historyId ?? 'h'" />
        <MonitorView v-else-if="app.nav.view === 'monitor'" />
        <SettingsView v-else />
      </main>
      <div v-else class="empty-state"><h3>APIstein</h3><div>{{ bootError || '…' }}</div></div>
      <CopilotDrawer v-if="app.aiOpen" />
    </div>
    <StatusBar />
    <ModalHost />
    <div v-if="app.dragging" class="drop-overlay" data-testid="drop-overlay"><div class="drop-overlay-card">{{ tr('agent.dropOverlay') }}</div></div>
    <div class="toast-host"><div v-for="t in app.toasts" :key="t.id" class="toast" :class="t.kind" data-testid="toast">{{ t.msg }}</div></div>
  </div>
</template>