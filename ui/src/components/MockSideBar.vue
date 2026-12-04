<script setup lang="ts">
import { ref } from 'vue'
import { useApp } from '../stores/app'
import { useWorkspace } from '../stores/workspace'
import { dispatch } from '../api/dispatch'
import { t } from '../i18n'
import MethodBadge from './MethodBadge.vue'
import Switch from './Switch.vue'
import Popover from './Popover.vue'
import type { MockService } from '../api/types'
const app = useApp()
const ws = useWorkspace()
const menu = ref<{ x: number; y: number; svc: MockService } | null>(null)

async function toggle(s: MockService, on: boolean) {
  try {
    await dispatch(on ? 'mock.start' : 'mock.stop', { service_id: s.id })
    await ws.loadMock(); await ws.loadStatus()
  } catch (e: any) { app.toast(e.message, 'err'); await ws.loadMock() }
}
async function newService() {
  const name = prompt(t('mock.serviceName'), 'New Mock service')
  if (!name) return
  const r = await dispatch('mock.saveService', { service: { name } })
  await ws.loadMock()
  app.go({ view: 'mock', serviceId: r.id })
}
async function newRoute() {
  const svc = ws.services.find((s) => s.id === app.nav.serviceId) ?? ws.services[0]
  if (!svc) { app.toast(t('mock.needService'), 'err'); return }
  try {
    const r = await dispatch('mock.saveRoute', { service_id: svc.id, route: { method: 'GET', path: '/api/new-route-' + Math.floor(Math.random() * 900 + 100), name: t('mock.newRoute') } })
    await dispatch('mock.saveRule', { route_id: r.id, rule: { name: t('mock.normalRule'), status: 200, body: '{"code":"OK"}' } })
    await ws.loadMock()
    app.go({ view: 'mock', serviceId: svc.id, routeId: r.id })
  } catch (e: any) { app.toast(e.message, 'err') }
}
function openMenu(e: MouseEvent, svc: MockService) {
  const r = (e.currentTarget as HTMLElement).getBoundingClientRect()
  menu.value = { x: r.left, y: r.bottom + 4, svc }
}
async function saveSvc(patch: Partial<MockService>) {
  if (!menu.value) return
  const svc = menu.value.svc
  try { await dispatch('mock.saveService', { service: { ...svc, ...patch } }); await ws.loadMock(); await ws.loadStatus() } catch (e: any) { app.toast(e.message, 'err') }
  menu.value = null
}
async function copyBase(svc: MockService) {
  const port = svc.active_port ?? svc.port
  await navigator.clipboard.writeText(`http://127.0.0.1:${port}${svc.base_path}`)
  app.toast(t('common.copied')); menu.value = null
}
async function showKey(svc: MockService) {
  try { const r = await dispatch('mock.getLanKey', { service_id: svc.id }); await navigator.clipboard.writeText(r.key); app.toast(t('mock.keyCopied', { h: r.header })) } catch (e: any) { app.toast(e.message, 'err') }
  menu.value = null
}
async function delSvc(svc: MockService) {
  if (!confirm(t('mock.confirmDelete', { n: svc.name }))) return
  await dispatch('mock.deleteService', { id: svc.id }); await ws.loadMock(); await ws.loadStatus(); menu.value = null
}
</script>
<template>
  <aside class="sidebar" data-testid="mock-sidebar">
    <div class="sb-head">
      <span class="sb-title">{{ t('mock.title') }}</span>
      <span class="row gap-s"><button class="btn-ghost" data-testid="mock-new-service" @click="newService">{{ t('mock.newService') }}</button><button class="btn-secondary sm" data-testid="mock-new-route" @click="newRoute">＋ {{ t('mock.route') }}</button></span>
    </div>
    <div class="sb-list">
      <div v-if="!ws.services.length" class="hint" style="padding: 18px 10px; text-align: center">{{ t('mock.empty') }}</div>
      <template v-for="s in ws.services" :key="s.id">
        <div class="sb-group-head" style="color: var(--text-primary)" data-testid="mock-service" @click="app.go({ view: 'mock', serviceId: s.id })">
          <span class="srv-dot" :class="s.running ? 'on' : 'off'"></span>
          <span class="grow ellipsis">{{ s.name }} <span class="mono muted">:{{ s.active_port ?? s.port }}</span></span>
          <span @click.stop><Switch :model-value="s.running" data-testid="mock-switch" @update:model-value="(v: boolean) => toggle(s, v)" /></span>
          <button class="icon-btn" style="width: 22px; height: 22px" data-testid="mock-menu" @click.stop="openMenu($event, s)">···</button>
        </div>
        <div v-for="r in s.routes" :key="r.id" class="sb-item" :class="{ active: app.nav.view === 'mock' && app.nav.routeId === r.id }" data-testid="mock-route-item" @click="app.go({ view: 'mock', serviceId: s.id, routeId: r.id })">
          <div class="sb-item-row1"><span class="sb-item-name">{{ r.name || r.path }}</span><span class="count-pill">{{ r.rules.length }}</span><span v-if="r.chaos_preset !== 'normal'" class="st-badge st-warn" style="font-size: 10px">{{ r.chaos_preset }}</span></div>
          <div class="sb-item-row2"><MethodBadge :method="r.method" /><span class="sb-path mono">{{ r.path }}</span></div>
        </div>
      </template>
    </div>
    <Popover v-if="menu" :x="menu.x" :y="menu.y" @close="menu = null">
      <button class="pop-item" @click="copyBase(menu.svc)"><span>{{ t('mock.copyBase') }}</span><span></span></button>
      <div class="pop-sep"></div>
      <button class="pop-item" data-testid="mock-lan" @click="saveSvc({ lan_share: !menu.svc.lan_share })"><span>{{ t('mock.lan') }}</span><span>{{ menu.svc.lan_share ? '✓' : '' }}</span></button>
      <button v-if="menu.svc.lan_share" class="pop-item" @click="showKey(menu.svc)"><span>{{ t('mock.copyKey') }}</span><span class="kbd">X-APIstein-Mock-Key</span></button>
      <button class="pop-item" data-testid="mock-proxy" @click="saveSvc({ proxy_enabled: !menu.svc.proxy_enabled })"><span>{{ t('mock.proxy') }}</span><span>{{ menu.svc.proxy_enabled ? '✓' : '' }}</span></button>
      <div v-if="menu.svc.proxy_enabled" style="padding: 4px 8px"><input class="input-tech mono" style="width: 100%" :value="menu.svc.proxy_upstream" placeholder="http://upstream:8080" @change="saveSvc({ proxy_upstream: ($event.target as HTMLInputElement).value })" /></div>
      <div class="pop-sep"></div>
      <button class="pop-item" @click="delSvc(menu.svc)"><span class="err">{{ t('common.delete') }}</span><span></span></button>
    </Popover>
  </aside>
</template>