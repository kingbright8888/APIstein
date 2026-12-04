import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'

export class ApiError extends Error {
  code: string
  constructor(code: string, message: string) {
    super(message)
    this.code = code
  }
}

function normalize(e: unknown): ApiError {
  if (e && typeof e === 'object' && 'message' in (e as Record<string, unknown>)) {
    const o = e as { code?: string; message: string }
    return new ApiError(o.code ?? 'error', o.message)
  }
  return new ApiError('error', String(e))
}

/** The only way the UI talks to the Rust engine (FR-58). */
export async function dispatch<T = any>(action: string, payload: Record<string, any> = {}): Promise<T> {
  try {
    return await invoke<T>('dispatch', { action, payload })
  } catch (e) {
    throw normalize(e)
  }
}

export function onEvent<T = any>(name: string, cb: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(name, (ev) => cb(ev.payload))
}
