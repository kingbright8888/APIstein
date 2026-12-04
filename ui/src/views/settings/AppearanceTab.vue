<script setup lang="ts">
import { useApp, type Theme } from '../../stores/app'
import { t } from '../../i18n'
const app = useApp()
const themes: { k: Theme; c: string[] }[] = [{ k: 'glacier', c: ['#eaf1fc', '#1a6bff', '#06b6d4'] }, { k: 'aurora', c: ['#e5f5f4', '#0891b2', '#10b981'] }, { k: 'sapphire', c: ['#0b1324', '#38bdf8', '#2563eb'] }]
const keys: [string, string][] = [['Ctrl+K', 'set.key.cmd'], ['Ctrl+I', 'set.key.ai'], ['Ctrl+S', 'set.key.save'], ['Ctrl+Enter', 'set.key.send'], ['Alt+← / →', 'set.key.nav'], ['Ctrl+Shift+A', 'set.key.annot']]
</script>
<template>
  <div style="display: flex; flex-direction: column; gap: 14px; max-width: 760px" data-testid="set-look">
    <div class="card"><h4>{{ t('set.look.theme') }}</h4>
      <div class="row wrap"><div v-for="th in themes" :key="th.k" class="model-list-item" :class="{ active: app.theme === th.k }" style="width: 200px" :data-testid="'theme-card-' + th.k" @click="app.setTheme(th.k)"><div class="row"><span v-for="c in th.c" :key="c" class="legend-dot" :style="{ background: c, width: '18px', height: '18px', border: '1px solid var(--border-hairline)' }"></span></div><b>{{ t('theme.' + th.k) }}</b></div></div></div>
    <div class="card"><h4>{{ t('set.look.lang') }}</h4>
      <div class="seg-switch" style="align-self: flex-start"><button class="seg-btn" :class="{ active: app.locale === 'zh-CN' }" data-testid="set-lang-zh" @click="app.setLocale('zh-CN')">简体中文</button><button class="seg-btn" :class="{ active: app.locale === 'en-US' }" data-testid="set-lang-en" @click="app.setLocale('en-US')">English</button></div>
      <div class="hint">{{ t('set.look.langHint') }}</div></div>
    <div class="card"><h4>{{ t('set.look.keys') }}</h4><table class="tech-table"><tbody><tr v-for="k in keys" :key="k[0]"><td style="width: 180px"><span class="kbd">{{ k[0] }}</span></td><td>{{ t(k[1]) }}</td></tr></tbody></table></div>
  </div>
</template>