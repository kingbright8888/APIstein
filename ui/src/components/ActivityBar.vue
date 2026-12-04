<script setup lang="ts">
import { useApp, type View } from '../stores/app'
import { t } from '../i18n'
const app = useApp()
const items: { v: View; k: string; icon: string }[] = [
  { v: 'agent', k: 'nav.agent', icon: 'M12 3l1.8 5.4L19 10l-5.2 1.6L12 17l-1.8-5.4L5 10l5.2-1.6L12 3z' },
  { v: 'apis', k: 'nav.apis', icon: 'M4 6a2 2 0 0 1 2-2h4.5l2 2H18a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6z' },
  { v: 'mock', k: 'nav.mock', icon: 'M3 4h18v6H3zM3 14h18v6H3zM7 7h.01M7 17h.01' },
  { v: 'history', k: 'nav.history', icon: 'M12 3.5a8.5 8.5 0 1 0 0 17 8.5 8.5 0 0 0 0-17zM12 7.5V12l3 1.5' },
  { v: 'monitor', k: 'nav.monitor', icon: 'M22 12h-4l-3 8-6-16-3 8H2' },
]
</script>
<template>
  <nav class="activity-bar">
    <button v-for="i in items" :key="i.v" class="act-item" :class="{ active: app.nav.view === i.v }" :data-testid="'act-' + i.v" :title="t(i.k)" @click="app.switchView(i.v)">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><path :d="i.icon" /></svg>
      <span>{{ t(i.k) }}</span>
    </button>
    <div class="act-spacer"></div>
    <button class="act-item" :class="{ active: app.nav.view === 'settings' }" data-testid="act-settings" :title="t('nav.settings')" @click="app.switchView('settings')">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85"><circle cx="12" cy="12" r="3" /><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1" /></svg>
      <span>{{ t('nav.settings') }}</span>
    </button>
  </nav>
</template>