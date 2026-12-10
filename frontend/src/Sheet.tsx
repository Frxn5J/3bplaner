import { type ReactNode, useRef } from 'react'
import { useDialog } from './useDialog'

type Props = {
  title: string
  onClose: () => void
  children: ReactNode
  footer?: ReactNode
  /** Height follows the content instead of filling most of the screen. */
  compact?: boolean
}

export default function Sheet({ title, onClose, children, footer, compact }: Props) {
  const dialog = useRef<HTMLDivElement>(null)
  useDialog(dialog, onClose)

  return (
    <div className="sheet-backdrop sheet-backdrop-top" onClick={onClose}>
      <div
        ref={dialog}
        tabIndex={-1}
        className={compact ? 'sheet panel panel-compact' : 'sheet panel'}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onClick={(e) => e.stopPropagation()}
      >
        <header className="panel-head">
          <h2>{title}</h2>
          <button className="panel-close" onClick={onClose} aria-label="Cerrar">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" aria-hidden="true">
              <path d="M6 6l12 12M18 6 6 18" />
            </svg>
          </button>
        </header>
        <div className="panel-body">{children}</div>
        {footer && <footer className="panel-foot">{footer}</footer>}
      </div>
    </div>
  )
}
