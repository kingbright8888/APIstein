<script setup lang="ts">
import { nextTick, onMounted, reactive, ref } from 'vue'
import { dispatch } from '../api/dispatch'
import { useApp } from '../stores/app'
import { useCopilot } from '../stores/copilot'
import { t } from '../i18n'
import { readFileDataUrl } from '../util'
import ModalFrame from '../components/ModalFrame.vue'
const emit = defineEmits<{ (e: 'close'): void }>()
const app = useApp()
const cp = useCopilot()
const cv = ref<HTMLCanvasElement>()
const tool = ref<'rect' | 'arrow' | 'step' | 'text' | 'mosaic'>('rect')
const color = ref('#EF4444')
const stack = ref<ImageData[]>([])
const st = reactive({ drawing: false, sx: 0, sy: 0, step: 1, snap: null as ImageData | null, text: { show: false, x: 0, y: 0, v: '' } })
const imgInput = ref<HTMLInputElement>()
const textInput = ref<HTMLInputElement>()
const W = 840
let ctx: CanvasRenderingContext2D

async function loadImage(src: string) {
  const img = new Image()
  await new Promise<void>((res, rej) => { img.onload = () => res(); img.onerror = () => rej(new Error('image')); img.src = src })
  const c = cv.value!
  c.width = W
  c.height = Math.round((img.height / img.width) * W)
  ctx = c.getContext('2d', { willReadFrequently: true })!
  ctx.drawImage(img, 0, 0, c.width, c.height)
  stack.value = []
  st.step = 1
}
async function capture() {
  try {
    const r = await dispatch('capture.window')
    await loadImage(r.data_url)
  } catch (e: any) {
    app.toast(t('annot.captureFail', { m: e.message }), 'err')
    const c = cv.value!
    c.width = W; c.height = 420
    ctx = c.getContext('2d', { willReadFrequently: true })!
    ctx.fillStyle = '#fff'; ctx.fillRect(0, 0, c.width, c.height)
  }
}
onMounted(async () => { await nextTick(); await capture() })

function pos(e: MouseEvent) {
  const c = cv.value!
  const r = c.getBoundingClientRect()
  return { x: ((e.clientX - r.left) / r.width) * c.width, y: ((e.clientY - r.top) / r.height) * c.height }
}
function pushUndo() { stack.value.push(ctx.getImageData(0, 0, cv.value!.width, cv.value!.height)); if (stack.value.length > 40) stack.value.shift() }
function undo() { const s = stack.value.pop(); if (s) ctx.putImageData(s, 0, 0) }

/** Real pixel mosaic: every block is replaced by its average colour, the original pixels are gone. */
function mosaic(c: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, block = 10) {
  x = Math.max(0, Math.floor(x)); y = Math.max(0, Math.floor(y))
  w = Math.min(Math.floor(w), c.canvas.width - x); h = Math.min(Math.floor(h), c.canvas.height - y)
  if (w < 2 || h < 2) return
  const data = c.getImageData(x, y, w, h)
  for (let by = 0; by < h; by += block) for (let bx = 0; bx < w; bx += block) {
    let r = 0, g = 0, b = 0, n = 0
    const bw = Math.min(block, w - bx), bh = Math.min(block, h - by)
    for (let j = 0; j < bh; j++) for (let i = 0; i < bw; i++) { const k = ((by + j) * w + bx + i) * 4; r += data.data[k]; g += data.data[k + 1]; b += data.data[k + 2]; n++ }
    r = Math.round(r / n); g = Math.round(g / n); b = Math.round(b / n)
    for (let j = 0; j < bh; j++) for (let i = 0; i < bw; i++) { const k = ((by + j) * w + bx + i) * 4; data.data[k] = r; data.data[k + 1] = g; data.data[k + 2] = b }
  }
  c.putImageData(data, x, y)
}
function arrow(x1: number, y1: number, x2: number, y2: number) {
  ctx.strokeStyle = color.value; ctx.fillStyle = color.value; ctx.lineWidth = 3
  ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke()
  const a = Math.atan2(y2 - y1, x2 - x1)
  ctx.beginPath(); ctx.moveTo(x2, y2); ctx.lineTo(x2 - 14 * Math.cos(a - 0.4), y2 - 14 * Math.sin(a - 0.4)); ctx.lineTo(x2 - 14 * Math.cos(a + 0.4), y2 - 14 * Math.sin(a + 0.4)); ctx.closePath(); ctx.fill()
}
function down(e: MouseEvent) {
  const p = pos(e)
  if (tool.value === 'step') {
    pushUndo()
    ctx.fillStyle = color.value; ctx.beginPath(); ctx.arc(p.x, p.y, 13, 0, Math.PI * 2); ctx.fill()
    ctx.fillStyle = '#fff'; ctx.font = 'bold 15px sans-serif'; ctx.textAlign = 'center'; ctx.textBaseline = 'middle'
    ctx.fillText(String.fromCharCode(0x2460 + ((st.step - 1) % 20)), p.x, p.y + 1)
    st.step++
    return
  }
  if (tool.value === 'text') { st.text = { show: true, x: p.x, y: p.y, v: '' }; nextTick(() => textInput.value?.focus()); return }
  pushUndo()
  st.drawing = true; st.sx = p.x; st.sy = p.y
  st.snap = ctx.getImageData(0, 0, cv.value!.width, cv.value!.height)
}
function move(e: MouseEvent) {
  if (!st.drawing || !st.snap) return
  const p = pos(e)
  ctx.putImageData(st.snap, 0, 0)
  if (tool.value === 'rect') { ctx.strokeStyle = color.value; ctx.lineWidth = 3; ctx.strokeRect(st.sx, st.sy, p.x - st.sx, p.y - st.sy) }
  else if (tool.value === 'arrow') arrow(st.sx, st.sy, p.x, p.y)
  else if (tool.value === 'mosaic') { ctx.strokeStyle = 'rgba(26,107,255,.8)'; ctx.setLineDash([5, 4]); ctx.lineWidth = 1; ctx.strokeRect(st.sx, st.sy, p.x - st.sx, p.y - st.sy); ctx.setLineDash([]) }
}
function up(e: MouseEvent) {
  if (!st.drawing || !st.snap) return
  st.drawing = false
  const p = pos(e)
  if (tool.value === 'mosaic') {
    ctx.putImageData(st.snap, 0, 0)
    mosaic(ctx, Math.min(st.sx, p.x), Math.min(st.sy, p.y), Math.abs(p.x - st.sx), Math.abs(p.y - st.sy))
  }
  st.snap = null
}
function commitText() {
  if (st.text.v.trim()) { pushUndo(); ctx.fillStyle = color.value; ctx.font = 'bold 16px sans-serif'; ctx.textAlign = 'left'; ctx.textBaseline = 'top'; ctx.fillText(st.text.v, st.text.x, st.text.y) }
  st.text.show = false
}
async function importImg(ev: Event) {
  const f = (ev.target as HTMLInputElement).files?.[0]
  if (f) await loadImage(await readFileDataUrl(f))
  ;(ev.target as HTMLInputElement).value = ''
}
async function copyImg() {
  cv.value!.toBlob(async (b) => {
    try { await navigator.clipboard.write([new ClipboardItem({ 'image/png': b! })]); app.toast(t('annot.copied')) } catch (e: any) { app.toast(e.message, 'err') }
  })
}
async function exportPng() {
  const data = cv.value!.toDataURL('image/png').split(',')[1]
  const r = await dispatch('app.saveBase64', { filename: 'apistein-annotation.png', base64: data })
  if (r.path) app.toast(t('agent.exported', { p: r.path }))
}
function sendAi() {
  cp.pendingImages = [cv.value!.toDataURL('image/png')]
  cp.draft = t('annot.prompt')
  app.aiOpen = true
  emit('close')
}
const colors = ['#EF4444', '#1A6BFF', '#F59E0B', '#10B981']
</script>
<template>
  <ModalFrame :title="'📷 ' + t('annot.title')" width="900px" top="3vh" @close="emit('close')">
    <div class="row wrap" data-testid="annot-tools">
      <button v-for="k in (['rect', 'arrow', 'step', 'text', 'mosaic'] as const)" :key="k" class="btn-secondary sm annot-t" :class="{ active: tool === k }" :data-testid="'tool-' + k" @click="tool = k">{{ t('annot.' + k) }}</button>
      <span class="row gap-s"><button v-for="c in colors" :key="c" type="button" :style="{ width: '16px', height: '16px', borderRadius: '50%', background: c, border: color === c ? '2px solid var(--text-primary)' : '2px solid #fff', cursor: 'pointer' }" @click="color = c"></button></span>
      <div class="grow"></div>
      <button class="btn-ghost" @click="imgInput?.click()">{{ t('annot.import') }}</button><input ref="imgInput" type="file" accept="image/*" style="display: none" @change="importImg" />
      <button class="btn-ghost" data-testid="annot-undo" @click="undo">↶ {{ t('annot.undo') }}</button><button class="btn-ghost" data-testid="annot-clear" @click="capture">{{ t('annot.clear') }}</button>
    </div>
    <div style="position: relative; align-self: center; max-width: 100%">
      <canvas ref="cv" data-testid="annot-canvas" style="max-width: 100%; border: 1px solid var(--border-hairline); border-radius: 8px; cursor: crosshair; background: #fff" @mousedown="down" @mousemove="move" @mouseup="up" @mouseleave="up"></canvas>
      <input v-if="st.text.show" ref="textInput" v-model="st.text.v" class="input-tech" :style="{ position: 'absolute', left: (st.text.x / (cv?.width || 1)) * 100 + '%', top: (st.text.y / (cv?.height || 1)) * 100 + '%', width: '200px', border: '2px solid ' + color }" :placeholder="t('annot.textPh')" @keyup.enter="commitText" @blur="commitText" />
    </div>
    <div class="row wrap"><span class="hint grow">{{ t('annot.hint') }}</span><button class="btn-secondary" data-testid="annot-copy" @click="copyImg">{{ t('annot.copy') }}</button><button class="btn-secondary" data-testid="annot-export" @click="exportPng">{{ t('annot.export') }}</button><button class="btn-primary" data-testid="annot-ai" @click="sendAi">✨ {{ t('annot.sendAi') }}</button></div>
  </ModalFrame>
</template>
