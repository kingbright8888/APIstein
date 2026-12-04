<script setup lang="ts">
import { computed } from 'vue'
import { useApp } from '../stores/app'
import { t } from '../i18n'
import AiModels from './settings/AiModels.vue'
import MemoryTab from './settings/MemoryTab.vue'
import EnvTab from './settings/EnvTab.vue'
import NetworkTab from './settings/NetworkTab.vue'
import GuardTab from './settings/GuardTab.vue'
import StorageTab from './settings/StorageTab.vue'
import AppearanceTab from './settings/AppearanceTab.vue'
const app = useApp()
const tab = computed(() => app.nav.settingsTab ?? 0)
const tabs = ['ai', 'memory', 'env', 'net', 'guard', 'storage', 'look']
function go(i: number) { app.go({ view: 'settings', settingsTab: i }) }
</script>
<template>
  <div class="workbench" style="flex-direction: row" data-testid="settings-view">
    <div class="settings-nav">
      <div class="hint" style="padding: 4px 10px 8px; font-weight: 700">{{ t('set.title') }}</div>
      <button v-for="(k, i) in tabs" :key="k" class="mod-btn" :class="{ active: tab === i }" :data-testid="'set-tab-' + k" @click="go(i)"><span>{{ i + 1 }}. {{ t('set.tab.' + k) }}</span></button>
    </div>
    <div class="dash-scroll" style="flex: 1">
      <AiModels v-if="tab === 0" /><MemoryTab v-else-if="tab === 1" /><EnvTab v-else-if="tab === 2" /><NetworkTab v-else-if="tab === 3" /><GuardTab v-else-if="tab === 4" /><StorageTab v-else-if="tab === 5" /><AppearanceTab v-else />
    </div>
  </div>
</template>