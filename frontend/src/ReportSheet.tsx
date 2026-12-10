import { useState } from 'react'
import type { ReportReason } from './communityApi'
import Sheet from './Sheet'

const REASONS: { id: ReportReason; label: string }[] = [
  { id: 'ofensivo', label: 'Contenido ofensivo' },
  { id: 'spam', label: 'Spam o publicidad' },
  { id: 'personal', label: 'Datos personales' },
  { id: 'otro', label: 'Otro motivo' },
]

type Props = {
  /** What is being reported, to put in the wording: "receta", "oferta". */
  what: string
  /** Sends the report. If it throws, its message is shown. */
  onSend: (reason: ReportReason) => Promise<void>
  onClose: () => void
}

/** The same reasons and wording for anything people can report. */
export default function ReportSheet({ what, onSend, onClose }: Props) {
  const [reason, setReason] = useState<ReportReason>('ofensivo')
  const [state, setState] = useState<'idle' | 'sending' | 'done'>('idle')
  const [error, setError] = useState<string | null>(null)

  const send = async () => {
    setState('sending')
    setError(null)
    try {
      await onSend(reason)
      setState('done')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'No se pudo enviar el reporte.')
      setState('idle')
    }
  }

  return (
    <Sheet
      compact
      title={`Reportar ${what}`}
      onClose={onClose}
      footer={
        state === 'done' ? (
          <button className="btn-primary" onClick={onClose}>
            Listo
          </button>
        ) : (
          <button className="btn-primary" disabled={state === 'sending'} onClick={send}>
            {state === 'sending' ? 'Enviando…' : 'Enviar reporte'}
          </button>
        )
      }
    >
      {state === 'done' ? (
        <p className="hint-left" role="status">
          Gracias. Revisaremos esta {what}.
        </p>
      ) : (
        <>
          <p className="hint-left">
            Cuéntanos qué tiene de malo. Si varias personas la reportan, se oculta mientras la revisamos.
          </p>
          <label className="field">
            <span>Motivo</span>
            <select className="search" value={reason} onChange={(e) => setReason(e.target.value as ReportReason)}>
              {REASONS.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.label}
                </option>
              ))}
            </select>
          </label>
          {error && (
            <p className="error-text" role="alert">
              {error}
            </p>
          )}
        </>
      )}
    </Sheet>
  )
}
