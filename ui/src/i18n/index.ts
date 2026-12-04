import { ref } from 'vue'
import zh from './zh'
import en from './en'

export type Locale = 'zh-CN' | 'en-US'
export const locale = ref<Locale>('zh-CN')

/** Reactive translation: reading `locale.value` makes every caller re-render on switch (FR-69). */
export function t(key: string, params?: Record<string, string | number>): string {
  const dict = locale.value === 'en-US' ? en : zh
  let s = dict[key] ?? zh[key] ?? key
  if (params) for (const [k, v] of Object.entries(params)) s = s.split(`{${k}}`).join(String(v))
  return s
}

export function setLocaleValue(l: Locale) {
  locale.value = l
  document.documentElement.lang = l
}

export { zh, en }
