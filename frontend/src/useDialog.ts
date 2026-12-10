import { type RefObject, useEffect, useRef } from 'react'

// Only the top-most dialog reacts to the keyboard, so a sheet opened over another one is the
// one that takes Escape and keeps Tab.
const stack: symbol[] = []

const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'

const shown = (el: HTMLElement) => el.getClientRects().length > 0

/**
 * What a dialog owes a keyboard user: focus moves into it when it opens, Tab and Shift+Tab stay
 * inside it, Escape closes it, and focus goes back to what opened it. It also stops the page
 * behind from scrolling.
 */
export function useDialog(ref: RefObject<HTMLElement | null>, onClose: () => void) {
  const closeRef = useRef(onClose)
  useEffect(() => {
    closeRef.current = onClose
  })

  useEffect(() => {
    const dialog = ref.current
    const me = Symbol()
    stack.push(me)

    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null
    const inside = () => (dialog ? [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(shown) : [])

    // A field that asked for focus itself (autoFocus) keeps it; otherwise the first control gets it.
    if (dialog && !dialog.contains(document.activeElement)) (inside()[0] ?? dialog).focus()

    const onKey = (e: KeyboardEvent) => {
      if (stack[stack.length - 1] !== me) return
      if (e.key === 'Escape') {
        closeRef.current()
        return
      }
      if (e.key !== 'Tab' || !dialog) return
      const items = inside()
      if (items.length === 0) {
        e.preventDefault()
        return
      }
      const first = items[0]
      const last = items[items.length - 1]
      const active = document.activeElement
      if (!dialog.contains(active)) {
        e.preventDefault()
        first.focus()
      } else if (e.shiftKey && active === first) {
        e.preventDefault()
        last.focus()
      } else if (!e.shiftKey && active === last) {
        e.preventDefault()
        first.focus()
      }
    }
    document.addEventListener('keydown', onKey)

    const previous = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    return () => {
      document.removeEventListener('keydown', onKey)
      stack.splice(stack.indexOf(me), 1)
      document.body.style.overflow = previous
      if (opener?.isConnected) opener.focus()
    }
  }, [ref])
}
