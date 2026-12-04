<script setup lang="ts">
import type { KV } from '../api/types'
import { t } from '../i18n'
const props = defineProps<{ modelValue: KV[]; keyPlaceholder?: string; valuePlaceholder?: string; secretValues?: boolean; hideAdd?: boolean }>()
const emit = defineEmits<{ (e: 'update:modelValue', v: KV[]): void; (e: 'change'): void }>()
function upd(i: number, patch: Partial<KV>) {
  const next = props.modelValue.map((r, j) => (j === i ? { ...r, ...patch } : r))
  emit('update:modelValue', next)
  emit('change')
}
function add() {
  emit('update:modelValue', [...props.modelValue, { key: '', value: '', enabled: true, desc: '' }])
  emit('change')
}
function del(i: number) {
  emit('update:modelValue', props.modelValue.filter((_, j) => j !== i))
  emit('change')
}
</script>
<template>
  <div>
    <table class="kv-table">
      <tbody>
        <tr v-for="(r, i) in modelValue" :key="i">
          <td style="width: 26px"><input type="checkbox" :checked="r.enabled" @change="upd(i, { enabled: ($event.target as HTMLInputElement).checked })" /></td>
          <td style="width: 34%"><input class="input-tech mono" :value="r.key" :placeholder="keyPlaceholder ?? 'key'" :disabled="r.desc === 'path'" @input="upd(i, { key: ($event.target as HTMLInputElement).value })" /></td>
          <td><input class="input-tech mono" :value="r.value" :type="secretValues ? 'password' : 'text'" :placeholder="valuePlaceholder ?? 'value'" @input="upd(i, { value: ($event.target as HTMLInputElement).value })" /></td>
          <td style="width: 40px; text-align: center"><span v-if="r.desc === 'path'" class="kbd">path</span><span v-else-if="r.desc === 'file'" class="kbd">file</span></td>
          <td style="width: 28px"><button class="icon-btn" :title="t('common.delete')" @click="del(i)">×</button></td>
        </tr>
      </tbody>
    </table>
    <button v-if="!hideAdd" class="btn-ghost" style="margin-top: 4px" @click="add">＋ {{ t('common.add') }}</button>
  </div>
</template>