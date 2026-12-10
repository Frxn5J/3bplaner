import { useEffect, useState } from 'react'
import { useObjectUrl } from './image'
import {
  deleteIrrepetible,
  getIrrepetible,
  type Irrepetible,
  irrepetiblePhoto,
  listIrrepetibles,
  publishIrrepetible,
  reportIrrepetible,
  sawIrrepetible,
  unsawIrrepetible,
} from './irrepetiblesApi'
import { formatCents, parsePesos } from './prices'
import ReportSheet from './ReportSheet'
import Sheet from './Sheet'

const MIN_DESCRIPTION = 8
const MAX_DESCRIPTION = 400

const rangeText = (min: number, max: number) =>
  min === max ? formatCents(min) : `${formatCents(min)} – ${formatCents(max)}`

/** What to show as the price: the range people agree on, else the price that was posted. */
const shownPrice = (i: Irrepetible) => (i.range ? rangeText(i.range.min_cents, i.range.max_cents) : formatCents(i.price_cents))

const seenText = (n: number) =>
  n === 0 ? 'Nadie más lo ha visto todavía.' : n === 1 ? '1 persona más lo vio.' : `${n} personas más lo vieron.`

// ---- post an offer -----------------------------------------------------------

function PublishSheet({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const [photo, setPhoto] = useState<Blob | null>(null)
  const [description, setDescription] = useState('')
  const [priceText, setPriceText] = useState('')
  const [sending, setSending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const preview = useObjectUrl(photo)

  const pesos = parsePesos(priceText)
  const text = description.trim()
  const ready = photo !== null && text.length >= MIN_DESCRIPTION && pesos !== null

  const send = async () => {
    if (!photo || pesos === null || !ready) return
    setSending(true)
    setError(null)
    try {
      await publishIrrepetible(photo, text, pesos)
      onDone()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'No se pudo publicar la oferta.')
      setSending(false)
    }
  }

  return (
    <Sheet
      title="Publicar oferta"
      onClose={onClose}
      footer={
        <button className="btn-primary" disabled={!ready || sending} onClick={send}>
          {sending ? 'Publicando…' : 'Publicar'}
        </button>
      }
    >
      <p className="hint-left">
        Sube una oferta de la sección Los irrepetibles de la tienda. Necesita foto, descripción y precio.
      </p>

      <label className="photo-pick">
        {preview ? <img src={preview} alt="Foto de la oferta" /> : <span>📷 Agregar foto (obligatoria)</span>}
        <input type="file" accept="image/*" onChange={(e) => setPhoto(e.target.files?.[0] ?? null)} />
      </label>
      {photo && (
        <p className="hint-left">
          Antes de publicarla, la foto se envía a un servicio de revisión de imágenes (OpenAI) para comprobar que
          cumple las reglas. Si no las cumple, no se publica.
        </p>
      )}

      <label className="field">
        <span>Descripción</span>
        <textarea
          className="search"
          value={description}
          maxLength={MAX_DESCRIPTION}
          onChange={(e) => setDescription(e.target.value)}
          placeholder="Qué es, marca, tamaño, en qué tienda lo viste"
        />
      </label>

      <label className="field">
        <span>Precio en pesos</span>
        <input
          className="search"
          inputMode="decimal"
          placeholder="Ej. 199.90"
          value={priceText}
          onChange={(e) => setPriceText(e.target.value)}
        />
      </label>

      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
    </Sheet>
  )
}

// ---- one offer -----------------------------------------------------------------

type Step = 'closed' | 'ask' | 'other'

function ItemSheet({
  id,
  onClose,
  onChanged,
  onDeleted,
}: {
  id: number
  onClose: () => void
  onChanged: (next: Irrepetible) => void
  onDeleted: () => void
}) {
  const [item, setItem] = useState<Irrepetible | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [step, setStep] = useState<Step>('closed')
  const [priceText, setPriceText] = useState('')
  const [note, setNote] = useState<string | null>(null)
  const [reporting, setReporting] = useState(false)

  useEffect(() => {
    const ctrl = new AbortController()
    getIrrepetible(id, ctrl.signal)
      .then(setItem)
      .catch((e) => e.name !== 'AbortError' && setError(e.message))
    return () => ctrl.abort()
  }, [id])

  const apply = (next: Irrepetible) => {
    setItem(next)
    onChanged(next)
  }

  const answer = async (pesos: number | null) => {
    setBusy(true)
    setError(null)
    try {
      const next = await sawIrrepetible(id, pesos)
      apply(next)
      setStep('closed')
      setNote(
        next.range
          ? `Gracias. El precio de la comunidad es ${rangeText(next.range.min_cents, next.range.max_cents)}.`
          : `Gracias. Se mantiene el precio publicado (${formatCents(next.price_cents)}) hasta que más personas coincidan.`,
      )
    } catch (e) {
      setError(e instanceof Error ? e.message : 'No se pudo enviar tu respuesta.')
    } finally {
      setBusy(false)
    }
  }

  const sendOther = () => {
    const pesos = parsePesos(priceText)
    if (pesos === null) {
      setError('Escribe un precio entre $0.01 y $100,000.')
      return
    }
    void answer(pesos)
  }

  const takeBack = async () => {
    setBusy(true)
    setError(null)
    try {
      apply(await unsawIrrepetible(id))
      setNote(null)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'No se pudo quitar tu respuesta.')
    } finally {
      setBusy(false)
    }
  }

  const remove = async () => {
    if (!window.confirm('¿Eliminar esta oferta? Ya no la verá nadie.')) return
    setBusy(true)
    setError(null)
    try {
      await deleteIrrepetible(id)
      onDeleted()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'No se pudo eliminar.')
      setBusy(false)
    }
  }

  return (
    <>
      <Sheet
        title="Oferta irrepetible"
        onClose={onClose}
        footer={
          item && (
            <div className="foot-stack">
              {item.mine ? (
                <button className="btn-outline btn-danger" disabled={busy} onClick={remove}>
                  Eliminar mi oferta
                </button>
              ) : (
                <>
                  {item.my_cents === null && step === 'closed' && (
                    <button className="btn-primary" disabled={busy} onClick={() => setStep('ask')}>
                      Yo también lo vi
                    </button>
                  )}
                  <button className="link-btn" disabled={busy} onClick={() => setReporting(true)}>
                    Reportar oferta
                  </button>
                </>
              )}
            </div>
          )
        }
      >
        {error && (
          <p className="error-text" role="alert">
            {error}
          </p>
        )}
        {!item && !error && <p className="notice">Cargando…</p>}
        {item && (
          <>
            <img className="detail-photo" src={irrepetiblePhoto(item.id)} alt="" />
            <p className="steps">{item.description}</p>

            <p className="sheet-price">{shownPrice(item)}</p>
            {item.range ? (
              <>
                <p className="price-source">Precio de la comunidad, según {item.range.people} personas.</p>
                {item.range.min_cents !== item.price_cents || item.range.max_cents !== item.price_cents ? (
                  <p className="price-source">Se publicó a {formatCents(item.price_cents)}.</p>
                ) : null}
              </>
            ) : (
              <p className="price-source">Precio publicado. Cuando varias personas coincidan, se mostrará un rango.</p>
            )}
            <p className="price-source">{seenText(item.seen)}</p>

            {note && (
              <p className="banner banner-spaced" role="status">
                {note}
              </p>
            )}

            {!item.mine && item.my_cents !== null && step === 'closed' && (
              <div className="banner banner-spaced">
                <span>Tú lo viste a {formatCents(item.my_cents)}.</span>
                <button disabled={busy} onClick={() => setStep('ask')}>
                  Cambiar
                </button>
                <button disabled={busy} onClick={takeBack}>
                  Ya no lo vi
                </button>
              </div>
            )}

            {step === 'ask' && (
              <>
                <h3 className="group-title">¿A qué precio lo viste?</h3>
                <div className="add-row">
                  <button className="btn-outline" disabled={busy} onClick={() => void answer(null)}>
                    Al mismo precio ({formatCents(item.price_cents)})
                  </button>
                  <button className="btn-outline" disabled={busy} onClick={() => setStep('other')}>
                    A otro precio
                  </button>
                </div>
                <button className="link-btn" disabled={busy} onClick={() => setStep('closed')}>
                  Cancelar
                </button>
              </>
            )}

            {step === 'other' && (
              <>
                <label className="field">
                  <span>Precio en pesos</span>
                  <input
                    className="search"
                    inputMode="decimal"
                    placeholder="Ej. 189.90"
                    value={priceText}
                    onChange={(e) => setPriceText(e.target.value)}
                    onKeyDown={(e) => e.key === 'Enter' && !busy && sendOther()}
                    autoFocus
                  />
                </label>
                <div className="add-row">
                  <button className="btn-primary" disabled={busy || !priceText.trim()} onClick={sendOther}>
                    {busy ? 'Enviando…' : 'Enviar precio'}
                  </button>
                </div>
                <button className="link-btn" disabled={busy} onClick={() => setStep('ask')}>
                  Volver
                </button>
              </>
            )}
          </>
        )}
      </Sheet>
      {reporting && (
        <ReportSheet what="oferta" onSend={(reason) => reportIrrepetible(id, reason)} onClose={() => setReporting(false)} />
      )}
    </>
  )
}

// ---- the tab ---------------------------------------------------------------------

export default function IrrepetiblesTab() {
  const [page, setPage] = useState(1)
  const [items, setItems] = useState<Irrepetible[]>([])
  const [total, setTotal] = useState(0)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [reload, setReload] = useState(0)
  const [openId, setOpenId] = useState<number | null>(null)
  const [publishing, setPublishing] = useState(false)

  useEffect(() => {
    const ctrl = new AbortController()
    listIrrepetibles(page, ctrl.signal)
      .then((data) => {
        // A new offer can push another to the next page: show each one once.
        setItems((prev) =>
          page === 1 ? data.items : [...prev, ...data.items.filter((n) => !prev.some((p) => p.id === n.id))],
        )
        setTotal(data.total)
        setError(null)
        setLoading(false)
      })
      .catch((e) => {
        if (e.name !== 'AbortError') {
          setError(e.message)
          setLoading(false)
        }
      })
    return () => ctrl.abort()
  }, [page, reload])

  // The loading state is set where the request is asked for, not inside the effect that makes it.
  const refresh = () => {
    setLoading(true)
    setPage(1)
    setReload((n) => n + 1)
  }

  return (
    <div>
      <p className="hint-left">
        Ofertas de la sección Los irrepetibles de la tienda: productos que no aparecen en el catálogo. Las publica la
        comunidad.
      </p>
      <button className="btn-primary" onClick={() => setPublishing(true)}>
        ＋ Publicar oferta
      </button>

      {error && <p className="notice">{error}</p>}
      {!error && !loading && items.length === 0 && (
        <p className="empty">Aún no hay ofertas irrepetibles. Publica la primera que veas en la tienda.</p>
      )}

      <ul className="recipe-grid recipe-grid-top">
        {items.map((i) => (
          <li key={i.id}>
            <button className="recipe-card" onClick={() => setOpenId(i.id)}>
              <img className="recipe-photo" src={irrepetiblePhoto(i.id)} alt="" loading="lazy" />
              <span className="recipe-name deal-desc">{i.description}</span>
              <span className="deal-price">{shownPrice(i)}</span>
              <span className="recipe-meta">
                {i.range ? 'Precio de la comunidad' : 'Precio publicado'}
                {i.seen > 0 ? ` · ${i.seen} más lo vieron` : ''}
                {i.mine ? ' · tuya' : ''}
              </span>
            </button>
          </li>
        ))}
      </ul>

      {loading && <p className="notice">Cargando…</p>}
      {!loading && items.length < total && (
        <button
          className="more"
          onClick={() => {
            setLoading(true)
            setPage((n) => n + 1)
          }}
        >
          Cargar más ({total - items.length})
        </button>
      )}

      {publishing && (
        <PublishSheet
          onClose={() => setPublishing(false)}
          onDone={() => {
            setPublishing(false)
            refresh()
          }}
        />
      )}

      {openId !== null && (
        <ItemSheet
          id={openId}
          onClose={() => setOpenId(null)}
          onChanged={(next) => setItems((prev) => prev.map((i) => (i.id === next.id ? next : i)))}
          onDeleted={() => {
            setOpenId(null)
            refresh()
          }}
        />
      )}
    </div>
  )
}
