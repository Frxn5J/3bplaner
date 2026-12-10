import { useRef } from 'react'
import { acceptNotice, hasAccepted, useNotice } from './noticeState'
import Sheet from './Sheet'
import { useDialog } from './useDialog'

/** The text people accept, and can read again later in Settings. */
function NoticeText() {
  return (
    <>
      <p className="hint-left">
        3bPlaner es una app hecha para la comunidad, para ayudar a planear las compras y cuidar la economía de las
        familias. <strong>No tiene relación oficial con 3B ni con tiendas3b.com.</strong>
      </p>
      <ul className="notice-list">
        <li>
          Los productos, sus nombres e imágenes se toman del catálogo público de la tienda en línea. Pueden cambiar o
          no coincidir con lo que hay en la tienda.
        </li>
        <li>
          Los precios los pone la tienda en su sitio o los reportan personas de la comunidad. Son una guía y pueden ser
          distintos al precio que pagues.
        </li>
        <li>
          Las recetas y las ofertas de la comunidad las publican otras personas. La app no las escribe ni las
          garantiza.
        </li>
        <li>Los nombres y marcas que aparecen pertenecen a sus dueños.</li>
      </ul>
      <p className="hint-left">Puedes volver a leer este aviso cuando quieras en Configuración.</p>
    </>
  )
}

/**
 * Shown over the whole app until the notice is accepted: it has no close button, and neither a tap
 * outside nor Escape dismisses it. Accepting is remembered on this device.
 */
export function NoticeGate() {
  const accepted = hasAccepted(useNotice())
  return accepted ? null : <Gate />
}

function Gate() {
  const dialog = useRef<HTMLDivElement>(null)
  // Escape does nothing here on purpose; Tab stays inside and the button gets the focus.
  useDialog(dialog, () => {})

  return (
    <div className="sheet-backdrop sheet-backdrop-top">
      <div
        ref={dialog}
        tabIndex={-1}
        className="sheet panel panel-compact"
        role="dialog"
        aria-modal="true"
        aria-labelledby="notice-title"
      >
        <header className="panel-head">
          <h2 id="notice-title">Antes de empezar: esta app es independiente</h2>
        </header>
        <div className="panel-body">
          <NoticeText />
        </div>
        <footer className="panel-foot">
          <button className="btn-primary" onClick={acceptNotice}>
            Entiendo y acepto
          </button>
        </footer>
      </div>
    </div>
  )
}

/** The same notice, to read again from Settings. */
export function NoticeSheet({ onClose }: { onClose: () => void }) {
  const accepted = useNotice()
  return (
    <Sheet
      compact
      title="Aviso de independencia"
      onClose={onClose}
      footer={
        <button className="btn-primary" onClick={onClose}>
          Cerrar
        </button>
      }
    >
      <NoticeText />
      {accepted && (
        <p className="hint-left">
          Lo aceptaste el{' '}
          {new Date(accepted.at).toLocaleDateString('es-MX', { day: 'numeric', month: 'long', year: 'numeric' })}.
        </p>
      )}
    </Sheet>
  )
}
