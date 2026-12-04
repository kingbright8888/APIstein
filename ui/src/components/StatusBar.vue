<script setup lang="ts">
import { computed } from 'vue'
import { useWorkspace } from '../stores/workspace'
import { useApp } from '../stores/app'
import { t } from '../i18n'
const ws = useWorkspace()
const app = useApp()
const mocks = computed(() => ws.status.mock_running.map((m) => ':' + m.port).join(', '))
</script>
<template>
  <footer class="statusbar">
    <div class="status-group">
      <span class="row gap-s"><span class="srv-dot" :class="ws.status.sqlite_ready ? 'on' : 'off'"></span><span data-testid="status-db">{{ ws.status.sqlite_ready ? t('status.sqliteReady', { v: ws.status.db_version }) : t('status.sqliteWait') }}</span></span>
      <span data-testid="status-mock">{{ t('status.mocks', { n: ws.status.mock_running.length, ports: mocks }) }}</span>
      <span>{{ t('status.datasets', { n: ws.status.datasets }) }}</span>
      <span>{{ t('status.mode') }}</span>
    </div>
    <div class="status-group mono">
      <span>{{ app.drafts && Object.keys(app.drafts).length ? t('status.drafts', { n: Object.keys(app.drafts).length }) : t('status.zeroTab') }}</span>
      <span style="cursor: pointer; color: var(--accent-primary)" data-testid="status-locale" @click="app.setLocale(app.locale === 'zh-CN' ? 'en-US' : 'zh-CN')">{{ app.locale === 'zh-CN' ? '中文' : 'English' }}</span>
      <span>v2.0 Glacier Tech</span>
    </div>
  </footer>
</template>