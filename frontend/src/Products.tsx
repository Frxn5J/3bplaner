import { useEffect, useMemo, useState } from 'react'
import ProductDetail from './ProductDetail'
import { priceText } from './prices'

type Category = {
  id: number
  name: string
  parent_id: number
  product_count: number
}

type Product = {
  id: number
  name: string
  brand: string | null
  price_cents: number | null
  price_min_cents: number | null
  price_max_cents: number | null
  thumbnail_url: string | null
  in_stock: boolean
}

type ProductPage = { items: Product[]; total: number; page: number; per_page: number }

async function getJson<T>(url: string): Promise<T> {
  const res = await fetch(url)
  if (!res.ok) throw new Error(`HTTP ${res.status}`)
  return res.json()
}

export default function Products() {
  const [categories, setCategories] = useState<Category[]>([])
  const [topId, setTopId] = useState<number | null>(null)
  const [subId, setSubId] = useState<number | null>(null)
  const [search, setSearch] = useState('')
  const [query, setQuery] = useState('')
  const [items, setItems] = useState<Product[]>([])
  const [total, setTotal] = useState(0)
  const [page, setPage] = useState(1)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState(false)
  const [openId, setOpenId] = useState<number | null>(null)

  const selected = subId ?? topId

  useEffect(() => {
    getJson<Category[]>('/api/categories').then(setCategories).catch(() => setError(true))
  }, [])

  useEffect(() => {
    const t = setTimeout(() => setQuery(search.trim()), 300)
    return () => clearTimeout(t)
  }, [search])

  useEffect(() => {
    const ctrl = new AbortController()
    const params = new URLSearchParams({ page: String(page), per_page: '24' })
    if (selected) params.set('category', String(selected))
    if (query) params.set('q', query)

    setLoading(true)
    fetch(`/api/products?${params}`, { signal: ctrl.signal })
      .then((r) => (r.ok ? (r.json() as Promise<ProductPage>) : Promise.reject(new Error())))
      .then((data) => {
        setItems((prev) => (page === 1 ? data.items : [...prev, ...data.items]))
        setTotal(data.total)
        setError(false)
        setLoading(false)
      })
      .catch((e) => {
        if (e.name !== 'AbortError') {
          setError(true)
          setLoading(false)
        }
      })
    return () => ctrl.abort()
  }, [selected, query, page])

  const tops = useMemo(() => categories.filter((c) => c.parent_id === 0), [categories])
  const subs = useMemo(
    () => (topId ? categories.filter((c) => c.parent_id === topId) : []),
    [categories, topId],
  )

  const pickTop = (id: number | null) => {
    setTopId(id)
    setSubId(null)
    setPage(1)
  }
  const pickSub = (id: number | null) => {
    setSubId(id)
    setPage(1)
  }

  return (
    <div className="products">
      <input
        className="search"
        type="search"
        placeholder="Buscar productos"
        value={search}
        onChange={(e) => {
          setSearch(e.target.value)
          setPage(1)
        }}
      />

      <div className="chips" role="tablist" aria-label="Categorías">
        <button className="chip" aria-pressed={topId === null} onClick={() => pickTop(null)}>
          Todos
        </button>
        {tops.map((c) => (
          <button key={c.id} className="chip" aria-pressed={topId === c.id} onClick={() => pickTop(c.id)}>
            {c.name} <span className="chip-count">{c.product_count}</span>
          </button>
        ))}
      </div>

      {subs.length > 0 && (
        <div className="chips chips-sub" aria-label="Subcategorías">
          <button className="chip" aria-pressed={subId === null} onClick={() => pickSub(null)}>
            Todas
          </button>
          {subs.map((c) => (
            <button key={c.id} className="chip" aria-pressed={subId === c.id} onClick={() => pickSub(c.id)}>
              {c.name} <span className="chip-count">{c.product_count}</span>
            </button>
          ))}
        </div>
      )}

      {error && <p className="notice">No se pudieron cargar los productos. Revisa que el servidor esté encendido.</p>}

      {!error && !loading && items.length === 0 && <p className="notice">No hay productos para mostrar.</p>}

      <ul className="product-list">
        {items.map((p) => (
          <li key={p.id}>
            <button className="product-card" onClick={() => setOpenId(p.id)}>
              {p.thumbnail_url ? (
                <img src={p.thumbnail_url} alt="" loading="lazy" />
              ) : (
                <div className="product-img-empty" />
              )}
              <div className="product-info">
                <h3>{p.name}</h3>
                {p.brand && <p className="product-brand">{p.brand}</p>}
                <p className={priceText(p) === null ? 'price price-na' : 'price'}>
                  {priceText(p) ?? 'Precio no disponible'}
                </p>
              </div>
            </button>
          </li>
        ))}
      </ul>

      {loading && <p className="notice">Cargando…</p>}

      {!loading && items.length < total && (
        <button className="more" onClick={() => setPage((n) => n + 1)}>
          Cargar más ({total - items.length})
        </button>
      )}
      {openId !== null && (
        <ProductDetail
          id={openId}
          categories={categories}
          onClose={() => setOpenId(null)}
          onPriceChanged={(id, range) =>
            setItems((prev) =>
              prev.map((p) =>
                p.id === id
                  ? { ...p, price_min_cents: range?.min_cents ?? null, price_max_cents: range?.max_cents ?? null }
                  : p,
              ),
            )
          }
        />
      )}
    </div>
  )
}
