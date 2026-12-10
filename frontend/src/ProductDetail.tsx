import { useEffect, useRef, useState } from 'react'
import { solveChallenge } from './altcha'
import { request } from './communityApi'
import { deviceFingerprint } from './fingerprint'
import { formatCents, type PriceInfo, parsePesos, priceText, reportPrice, type ReportResult } from './prices'
import Sheet from './Sheet'
import { useDialog } from './useDialog'

type Category = { id: number; name: string }

type Detail = PriceInfo & {
  id: number
  name: string
  sku: string | null
  brand: string | null
  short_description: string
  description: string
  price_reports: number
  my_price_cents: number | null
  image_url: string | null
  in_stock: boolean
  category_ids: number[]
}

type Props = {
  id: number
  categories: Category[]
  onClose: () => void
  /** Lets the list behind update its price without reloading. */
  onPriceChanged: (id: number, range: ReportResult['range']) => void
}

function AddPriceSheet({
  product,
  onClose,
  onSent,
}: {
  product: Detail
  onClose: () => void
  onSent: (result: ReportResult) => void
}) {
  const [text, setText] = useState(product.my_price_cents !== null ? String(product.my_price_cents / 100) : '')
  const [error, setError] = useState<string | null>(null)
  const [sending, setSending] = useState(false)
  const [result, setResult] = useState<ReportResult | null>(null)
  // The server wants a bit of work done with every report; it is done while the person types.
  const [proof, setProof] = useState<string | null>(null)
  const [proofFailed, setProofFailed] = useState(false)
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    const ctrl = new AbortController()
    solveChallenge(ctrl.signal)
      .then((p) => {
        setProof(p)
        setProofFailed(false)
      })
      .catch((e) => e.name !== 'AbortError' && setProofFailed(true))
    return () => ctrl.abort()
  }, [attempt])

  const send = async () => {
    const pesos = parsePesos(text)
    if (pesos === null) {
      setError('Escribe un precio entre $0.01 y $100,000.')
      return
    }
    if (proof === null) return
    setSending(true)
    setError(null)
    try {
      const r = await reportPrice(product.id, pesos, proof, deviceFingerprint())
      setResult(r)
      onSent(r)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'No se pudo enviar el precio.')
      // A proof works once, whatever the outcome: prepare a new one.
      setProof(null)
      setAttempt((n) => n + 1)
    } finally {
      setSending(false)
    }
  }

  return (
    <Sheet
      compact
      title="Agregar precio"
      onClose={onClose}
      footer={
        result ? (
          <button className="btn-primary" onClick={onClose}>
            Listo
          </button>
        ) : (
          <button className="btn-primary" disabled={sending || !text.trim() || proof === null} onClick={send}>
            {sending ? 'Enviando…' : proof === null && !proofFailed ? 'Preparando…' : 'Enviar precio'}
          </button>
        )
      }
    >
      {result ? (
        <p className="hint-left" role="status">
          {result.range
            ? `Gracias. El precio de la comunidad para este producto es ${formatCents(result.range.min_cents)}${
                result.range.min_cents === result.range.max_cents ? '' : ` – ${formatCents(result.range.max_cents)}`
              }.`
            : `Gracias. El precio se mostrará cuando al menos ${result.needed_for_first_range} personas reporten un precio parecido.`}
        </p>
      ) : (
        <>
          <p className="hint-left">
            ¿Cuánto cuesta <strong>{product.name}</strong> en la tienda? Tu precio se suma al de otras personas para mostrar un rango confiable.
          </p>
          <label className="field">
            <span>Precio en pesos</span>
            <input
              className="search"
              inputMode="decimal"
              placeholder="Ej. 29.90"
              value={text}
              onChange={(e) => setText(e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && !sending && send()}
              autoFocus
            />
          </label>
          {proofFailed && (
            <p className="error-text" role="alert">
              No se pudo preparar el envío. Revisa tu conexión.{' '}
              <button className="link-btn" onClick={() => setAttempt((n) => n + 1)}>
                Reintentar
              </button>
            </p>
          )}
          {error && (
            <p className="error-text" role="alert">
              {error}
            </p>
          )}
          <p className="hint-left">
            Para evitar reportes falsos, junto con tu precio se envía una huella anónima de tu dispositivo (no se
            guarda nada personal).
          </p>
        </>
      )}
    </Sheet>
  )
}

export default function ProductDetail({ id, categories, onClose, onPriceChanged }: Props) {
  const [product, setProduct] = useState<Detail | null>(null)
  const [failed, setFailed] = useState(false)
  const [pricing, setPricing] = useState(false)
  const [reload, setReload] = useState(0)

  useEffect(() => {
    const ctrl = new AbortController()
    setFailed(false)
    request<Detail>(`/api/products/${id}`, { signal: ctrl.signal })
      .then(setProduct)
      .catch((e) => e.name !== 'AbortError' && setFailed(true))
    return () => ctrl.abort()
  }, [id, reload])

  // Focus, Tab, Escape and scroll lock. When the price sheet opens over this one it takes them.
  const dialog = useRef<HTMLDivElement>(null)
  useDialog(dialog, onClose)

  const names = product
    ? product.category_ids
        .map((cid) => categories.find((c) => c.id === cid)?.name)
        .filter((n): n is string => Boolean(n))
    : []

  const text = product ? product.description || product.short_description : ''
  const price = product ? priceText(product) : null
  const fromStore = product?.price_cents !== null && product?.price_cents !== undefined

  return (
    <div className="sheet-backdrop" onClick={onClose}>
      <div
        ref={dialog}
        tabIndex={-1}
        className="sheet"
        role="dialog"
        aria-modal="true"
        aria-label={product?.name ?? 'Detalle del producto'}
        onClick={(e) => e.stopPropagation()}
      >
        <button className="sheet-close" onClick={onClose} aria-label="Cerrar">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" aria-hidden="true">
            <path d="M6 6l12 12M18 6 6 18" />
          </svg>
        </button>

        {failed && <p className="notice">No se pudo cargar el producto.</p>}
        {!failed && !product && <p className="notice">Cargando…</p>}

        {product && (
          <>
            {product.image_url ? (
              <img className="sheet-img" src={product.image_url} alt={product.name} />
            ) : (
              <div className="sheet-img sheet-img-empty" />
            )}

            <div className="sheet-body">
              {product.brand && <p className="product-brand">{product.brand}</p>}
              <h2>{product.name}</h2>

              <p className={price === null ? 'sheet-price price-na' : 'sheet-price'}>{price ?? 'Precio no disponible'}</p>
              {!fromStore && price !== null && (
                <p className="price-source">
                  Precio reportado por la comunidad · {product.price_reports}{' '}
                  {product.price_reports === 1 ? 'reporte' : 'reportes'}
                </p>
              )}

              {!fromStore &&
                (price === null ? (
                  <button className="btn-primary price-btn" onClick={() => setPricing(true)}>
                    Agregar precio
                  </button>
                ) : (
                  <button className="link-btn price-link" onClick={() => setPricing(true)}>
                    {product.my_price_cents !== null
                      ? `Cambiar mi precio (${formatCents(product.my_price_cents)})`
                      : '¿Ves otro precio? Agregarlo'}
                  </button>
                ))}
              {!fromStore && price === null && product.my_price_cents !== null && (
                <p className="price-source">
                  Enviaste {formatCents(product.my_price_cents)}. Falta que otras personas confirmen el precio.
                </p>
              )}

              {names.length > 0 && (
                <div className="tags">
                  {names.map((n) => (
                    <span key={n} className="tag">
                      {n}
                    </span>
                  ))}
                </div>
              )}

              {text && <p className="sheet-text">{text}</p>}

              {product.sku && <p className="sheet-sku">Código: {product.sku}</p>}
            </div>
          </>
        )}
      </div>

      {pricing && product && (
        <AddPriceSheet
          product={product}
          onClose={() => setPricing(false)}
          onSent={(r) => {
            onPriceChanged(product.id, r.range)
            setReload((n) => n + 1)
          }}
        />
      )}
    </div>
  )
}
