import { useEffect, useState } from 'react'
import { GENERIC_GROUPS } from './generic'
import Sheet from './Sheet'
import type { Ingredient } from './types'

type Props = {
  /** Ingredients already in the recipe, to show how many of each were added. */
  current: Ingredient[]
  onAdd: (ingredient: Ingredient) => void
  onClose: () => void
  /** Replaces the heading, e.g. when the picker is used to leave things out. */
  title?: string
  /** Replaces the "×2" mark on what is already chosen. */
  mark?: string
}

type ProductHit = { id: number; name: string; brand: string | null; thumbnail_url: string | null }

export function ProductPicker({ current, onAdd, onClose, title = 'Agregar producto', mark }: Props) {
  const [search, setSearch] = useState('')
  const [hits, setHits] = useState<ProductHit[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState(false)

  useEffect(() => {
    const ctrl = new AbortController()
    const t = setTimeout(() => {
      const params = new URLSearchParams({ per_page: '40' })
      if (search.trim()) params.set('q', search.trim())
      setLoading(true)
      fetch(`/api/products?${params}`, { signal: ctrl.signal })
        .then((r) => (r.ok ? r.json() : Promise.reject(new Error())))
        .then((data: { items: ProductHit[] }) => {
          setHits(data.items)
          setError(false)
          setLoading(false)
        })
        .catch((e) => {
          if (e.name !== 'AbortError') {
            setError(true)
            setLoading(false)
          }
        })
    }, 250)
    return () => {
      clearTimeout(t)
      ctrl.abort()
    }
  }, [search])

  const added = (id: number) => {
    const found = current.find((i) => i.kind === 'product' && i.productId === id)
    return found ? found.qty : 0
  }

  return (
    <Sheet
      title={title}
      onClose={onClose}
      footer={
        <button className="btn-primary" onClick={onClose}>
          Listo
        </button>
      }
    >
      <input
        className="search"
        type="search"
        placeholder="Buscar producto"
        value={search}
        onChange={(e) => setSearch(e.target.value)}
        autoFocus
      />
      {error && <p className="notice">No se pudieron cargar los productos. Revisa que el servidor esté encendido.</p>}
      {!error && !loading && hits.length === 0 && <p className="notice">No se encontraron productos.</p>}
      <ul className="pick-list">
        {hits.map((p) => (
          <li key={p.id}>
            <button
              className="pick-row"
              aria-pressed={mark ? added(p.id) > 0 : undefined}
              onClick={() =>
                onAdd({ kind: 'product', productId: p.id, name: p.name, image: p.thumbnail_url, qty: 1 })
              }
            >
              {p.thumbnail_url ? <img src={p.thumbnail_url} alt="" loading="lazy" /> : <span className="pick-ph" />}
              <span className="pick-name">
                {p.name}
                {p.brand && <small>{p.brand}</small>}
              </span>
              {added(p.id) > 0 ? (
                <span className="badge">{mark ?? `×${added(p.id)}`}</span>
              ) : (
                <span className="pick-plus">＋</span>
              )}
            </button>
          </li>
        ))}
      </ul>
      {loading && <p className="notice">Cargando…</p>}
    </Sheet>
  )
}

export function GenericPicker({ current, onAdd, onClose, title = 'Agregar ingrediente', mark }: Props) {
  const [custom, setCustom] = useState('')

  const added = (name: string) =>
    current.find((i) => i.kind === 'generic' && i.name.toLowerCase() === name.toLowerCase())?.qty ?? 0

  const add = (name: string, emoji: string) => onAdd({ kind: 'generic', name, emoji, qty: 1, unit: 'pza' })

  return (
    <Sheet
      title={title}
      onClose={onClose}
      footer={
        <button className="btn-primary" onClick={onClose}>
          Listo
        </button>
      }
    >
      <form
        className="custom-row"
        onSubmit={(e) => {
          e.preventDefault()
          if (!custom.trim()) return
          add(custom.trim(), '🛒')
          setCustom('')
        }}
      >
        <input
          className="search"
          placeholder="Otro ingrediente (ej. orégano)"
          value={custom}
          onChange={(e) => setCustom(e.target.value)}
        />
        <button className="btn-small" type="submit" disabled={!custom.trim()}>
          Agregar
        </button>
      </form>

      {GENERIC_GROUPS.map((g) => (
        <section key={g.title}>
          <h3 className="group-title">{g.title}</h3>
          <ul className="emoji-grid">
            {g.items.map((it) => (
              <li key={it.name}>
                <button
                  className="emoji-tile"
                  aria-pressed={mark ? added(it.name) > 0 : undefined}
                  onClick={() => add(it.name, it.emoji)}
                >
                  <span className="emoji" aria-hidden="true">
                    {it.emoji}
                  </span>
                  <span>{it.name}</span>
                  {added(it.name) > 0 && <span className="badge badge-corner">{mark ?? `×${added(it.name)}`}</span>}
                </button>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </Sheet>
  )
}
