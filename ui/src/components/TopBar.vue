<script setup lang="ts">
import { computed, ref } from 'vue'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { t } from '../i18n'
import Popover from './Popover.vue'
const app = useApp()
const ws = useWorkspace()
const menu = ref<{ x: number; y: number } | null>(null)
const envLabel = computed(() => ws.envs)
function openMenu(e: MouseEvent) {
  const r = (e.currentTarget as HTMLElement).getBoundingClientRect()
  menu.value = { x: r.right, y: r.bottom + 6 }
}
async function switchEnv(ev: Event) { await ws.setActiveEnv((ev.target as HTMLSelectElement).value) }
</script>
<template>
  <header class="topbar">
    <div class="top-left">
      <div class="brand" @click="app.switchView('monitor')">
        <div class="brand-mark"><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2" /></svg></div>
        <span>APIstein</span>
      </div>
      <div style="display: inline-flex; gap: 2px; margin-left: 4px">
        <button class="icon-btn" data-testid="nav-back" :disabled="!app.canBack" :title="t('top.back') + ' (Alt+←)'" @click="app.back()">‹</button>
        <button class="icon-btn" data-testid="nav-forward" :disabled="!app.canForward" :title="t('top.forward') + ' (Alt+→)'" @click="app.forward()">›</button>
      </div>
    </div>
    <button class="cmd-trigger" data-testid="cmd-trigger" @click="app.openModal('cmd')">
      <span class="row"><span style="color: var(--accent-primary)">⌕</span><span>{{ t('top.search') }}</span></span>
      <span class="kbd">Ctrl K</span>
    </button>
    <div class="top-right">
      <div class="env-picker">
        <span class="env-dot"></span>
        <select data-testid="env-select" :value="ws.activeEnv?.id ?? ''" @change="switchEnv">
          <option v-if="!envLabel.length" value="">{{ t('top.noEnv') }}</option>
          <option v-for="e in envLabel" :key="e.id" :value="e.id">{{ e.name }}</option>
        </select>
      </div>
      <button class="top-ai-btn" :class="{ active: app.aiOpen }" data-testid="ai-toggle" @click="app.aiOpen = !app.aiOpen">✨ {{ t('top.ai') }}</button>
      <button class="icon-btn" data-testid="top-menu" :title="t('top.menu')" @click="openMenu">···</button>
    </div>
    <Popover v-if="menu" :x="menu.x" :y="menu.y" align="right" @close="menu = null">
      <div class="pop-sec">{{ t('top.language') }}</div>
      <button class="pop-item" :class="{ active: app.locale === 'zh-CN' }" data-testid="lang-zh" @click="app.setLocale('zh-CN'); menu = null"><span>简体中文 (zh-CN)</span><span>{{ app.locale === 'zh-CN' ? '✓' : '' }}</span></button>
      <button class="pop-item" :class="{ active: app.locale === 'en-US' }" data-testid="lang-en" @click="app.setLocale('en-US'); menu = null"><span>English (en-US)</span><span>{{ app.locale === 'en-US' ? '✓' : '' }}</span></button>
      <div class="pop-sep"></div>
      <div class="pop-sec">{{ t('top.theme') }}</div>
      <button class="pop-item" :class="{ active: app.theme === 'glacier' }" data-testid="theme-glacier" @click="app.setTheme('glacier'); menu = null"><span>{{ t('theme.glacier') }}</span><span>{{ app.theme === 'glacier' ? '✓' : '' }}</span></button>
      <button class="pop-item" :class="{ active: app.theme === 'aurora' }" data-testid="theme-aurora" @click="app.setTheme('aurora'); menu = null"><span>{{ t('theme.aurora') }}</span><span>{{ app.theme === 'aurora' ? '✓' : '' }}</span></button>
      <button class="pop-item" :class="{ active: app.theme === 'sapphire' }" data-testid="theme-sapphire" @click="app.setTheme('sapphire'); menu = null"><span>{{ t('theme.sapphire') }}</span><span>{{ app.theme === 'sapphire' ? '✓' : '' }}</span></button>
      <div class="pop-sep"></div>
      <div class="pop-sec">{{ t('top.tools') }}</div>
      <button class="pop-item" data-testid="open-annotator" @click="menu = null; app.openModal('annotator')"><span>{{ t('top.annotator') }}</span><span class="kbd">Ctrl+Shift+A</span></button>
      <button class="pop-item" data-testid="toggle-split" @click="menu = null; app.toggleSplit()"><span>{{ t('top.split') }}</span><span class="hint">{{ app.sideBySide ? t('top.splitH') : t('top.splitV') }}</span></button>
      <button class="pop-item" @click="menu = null; app.switchView('settings')"><span>{{ t('top.settings') }}</span><span></span></button>
    </Popover>
  </header>
</template>