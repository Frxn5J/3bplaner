import { useSyncExternalStore } from 'react'

export type Settings = {
  theme: 'auto' | 'light' | 'dark'
  textSize: 'normal' | 'large' | 'xlarge'
  /** Days after which bought items leave the list by themselves. 0 = never. */
  autoClearDays: 0 | 1 | 3 | 7
  confirmRemove: boolean
}

export const DEFAULTS: Settings = { theme: 'auto', textSize: 'normal', autoClearDays: 0, confirmRemove: false }

const KEY = '3bplaner:settings'

function load(): Settings {
  try {
    const raw = localStorage.getItem(KEY)
    if (raw) return sanitize(JSON.parse(raw))
  } catch {
    // Storage blocked or corrupt: fall back to defaults.
  }
  return DEFAULTS
}

/** Accepts anything (an imported backup, old data) and returns valid settings. */
export function sanitize(input: unknown): Settings {
  const s = (typeof input === 'object' && input !== null ? input : {}) as Record<string, unknown>
  const pick = <T,>(value: unknown, allowed: readonly T[], fallback: T): T =>
    allowed.includes(value as T) ? (value as T) : fallback
  return {
    theme: pick(s.theme, ['auto', 'light', 'dark'], DEFAULTS.theme),
    textSize: pick(s.textSize, ['normal', 'large', 'xlarge'], DEFAULTS.textSize),
    autoClearDays: pick(s.autoClearDays, [0, 1, 3, 7], DEFAULTS.autoClearDays),
    confirmRemove: typeof s.confirmRemove === 'boolean' ? s.confirmRemove : DEFAULTS.confirmRemove,
  }
}

let current = load()
const listeners = new Set<() => void>()

function apply(s: Settings) {
  const root = document.documentElement
  if (s.theme === 'auto') delete root.dataset.theme
  else root.dataset.theme = s.theme
  if (s.textSize === 'normal') delete root.dataset.text
  else root.dataset.text = s.textSize
}
apply(current)

export const getSettings = () => current

export function updateSettings(patch: Partial<Settings>) {
  current = sanitize({ ...current, ...patch })
  apply(current)
  try {
    localStorage.setItem(KEY, JSON.stringify(current))
  } catch {
    // Not persisted, still applied for this session.
  }
  listeners.forEach((l) => l())
}

export function useSettings(): Settings {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb)
      return () => listeners.delete(cb)
    },
    () => current,
  )
}
