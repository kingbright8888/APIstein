import { defineStore } from 'pinia'
import { ref } from 'vue'
import { t } from '../i18n'

export interface Msg {
  role: 'user' | 'ai'
  text: string
  source?: string
  scan_card?: { paths: string[]; preview: any; state?: 'pending' | 'done' | 'cancelled' }
  changes?: { change: any; diff: { title: string; before: string; after: string }; state?: 'pending' | 'applied' | 'rejected' }[]
  image?: string
}

export const useCopilot = defineStore('copilot', () => {
  const messages = ref<Msg[]>([])
  const busy = ref(false)
  const draft = ref('')
  const pendingImages = ref<string[]>([])
  /** Starts a fresh visible conversation (the backend buffer is cleared separately by ai.clearSession). */
  function resetConversation() {
    messages.value = [{ role: 'ai', text: t('ai.welcome'), source: 'local' }]
    draft.value = ''
    pendingImages.value = []
  }
  return { messages, busy, draft, pendingImages, resetConversation }
})