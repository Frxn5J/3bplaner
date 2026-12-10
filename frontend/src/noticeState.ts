import { useSyncExternalStore } from 'react'

/**
 * Number of the notice that was accepted. Raise it when the text changes in a way people must
 * read again: everyone is asked once more.
 */
export const NOTICE_VERSION = 1

const KEY = '3bplaner:notice'

export type Accepted = { version: number; at: number } | null

function load(): Accepted {
  try {
    const raw = localStorage.getItem(KEY)
    if (raw) {
      const v = JSON.parse(raw) as Partial<NonNullable<Accepted>>
      if (typeof v.version === 'number' && typeof v.at === 'number') return { version: v.version, at: v.at }
    }
  } catch {
    // Storage blocked or corrupt: it counts as not accepted.
  }
  return null
}

// Kept apart from the settings on purpose: a backup file must never be able to say "accepted".
let current = load()
const listeners = new Set<() => void>()

export const hasAccepted = (a: Accepted) => a?.version === NOTICE_VERSION

export function acceptNotice() {
  current = { version: NOTICE_VERSION, at: Date.now() }
  try {
    localStorage.setItem(KEY, JSON.stringify(current))
  } catch {
    // Not remembered next time; it still counts for this session.
  }
  listeners.forEach((l) => l())
}

export function useNotice(): Accepted {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb)
      return () => listeners.delete(cb)
    },
    () => current,
  )
}
