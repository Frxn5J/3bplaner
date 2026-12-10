import { useEffect, useState } from 'react'
import { formatCents } from './prices'
import { type Estimate, estimate, fetchPrices, type ProductPrice } from './total'
import { getSettings } from './settings'
import { addManualItem, clearChecked, removeItem, toggleItem, totalQty, useStore } from './store'
import { formatQty, type ListItem } from './types'

function Row({ item, recipeNames }: { item: ListItem; recipeNames: string[] }) {
  return (
    <li className={item.checked ? 'shop-row done' : 'shop-row'}>
      <button
        className="check"
        role="checkbox"
        aria-checked={item.checked}
        aria-label={item.name}
        onClick={() => toggleItem(item.key)}
      >
        {item.checked && (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="m5 12 5 5 9-10" />
          </svg>
        )}
      </button>
      {item.kind === 'generic' ? (
        <span className="ing-icon emoji" aria-hidden="true">
          {item.emoji}
        </span>
      ) : item.image ? (
        <img className="ing-icon" src={item.image} alt="" />
      ) : (
        <span className="ing-icon pick-ph" />
      )}
      <span className="shop-main">
        <span className="ing-name">{item.name}</span>
        {recipeNames.length > 0 && <small>{recipeNames.join(', ')}</small>}
      </span>
      <span className="ing-qty">
        {formatQty(totalQty(item))} {item.unit}
      </span>
      <button
        className="row-x"
        onClick={() => {
          if (!getSettings().confirmRemove || window.confirm(`¿Quitar "${item.name}" de la lista?`)) removeItem(item.key)
        }}
        aria-label={`Quitar ${item.name}`}
      >
        ×
      </button>
    </li>
  )
}

function rangeText(e: Estimate): string {
  return e.min === e.max ? formatCents(e.min) : `${formatCents(e.min)} – ${formatCents(e.max)}`
}

type PriceState = { prices: Map<number, ProductPrice>; status: 'loading' | 'ready' | 'failed' }

/** Product prices for the list, refetched only when the set of products changes. */
function useListPrices(list: ListItem[]): PriceState {
  const ids = [...new Set(list.flatMap((i) => (i.kind === 'product' && i.productId !== undefined ? [i.productId] : [])))]
    .sort((a, b) => a - b)
  const key = ids.join(',')
  const [state, setState] = useState<PriceState>({ prices: new Map(), status: 'loading' })

  useEffect(() => {
    if (key === '') {
      setState({ prices: new Map(), status: 'ready' })
      return
    }
    const ctrl = new AbortController()
    fetchPrices(key.split(',').map(Number), ctrl.signal)
      .then((rows) => setState({ prices: new Map(rows.map((r) => [r.id, r])), status: 'ready' }))
      .catch((e) => e.name !== 'AbortError' && setState((s) => ({ ...s, status: 'failed' })))
    return () => ctrl.abort()
  }, [key])

  return state
}

function TotalBar({ list, pending, state }: { list: ListItem[]; pending: ListItem[]; state: PriceState }) {
  const all = estimate(list, state.prices)
  const left = estimate(pending, state.prices)
  const bought = list.length - pending.length

  let value = rangeText(all)
  let note: string | null = null
  if (state.status === 'loading') {
    value = 'Calculando…'
  } else if (state.status === 'failed' && state.prices.size === 0) {
    value = 'Sin precio'
    note = 'No se pudieron consultar los precios.'
  } else if (all.priced === 0) {
    value = 'Sin precio'
    note = 'Aún no hay precios para estos artículos. Puedes agregarlos desde Productos.'
  } else if (all.unpriced > 0) {
    note = `${all.unpriced} ${all.unpriced === 1 ? 'artículo' : 'artículos'} sin precio no se incluye${all.unpriced === 1 ? '' : 'n'}.`
  }

  return (
    <div className="total-bar" aria-live="polite">
      <div className="total-main">
        <span>Total estimado</span>
        <strong>{value}</strong>
      </div>
      {bought > 0 && state.status === 'ready' && left.priced > 0 && (
        <p className="total-sub">Por comprar: {rangeText(left)}</p>
      )}
      {note && <p className="total-sub">{note}</p>}
    </div>
  )
}

export default function Shopping() {
  const { list, recipes, ready } = useStore()
  const [text, setText] = useState('')
  const priceState = useListPrices(list)

  const names = (item: ListItem) =>
    Object.keys(item.sources)
      .map((id) => recipes.find((r) => r.id === id)?.name)
      .filter((n): n is string => Boolean(n))

  const pending = list.filter((i) => !i.checked)
  const done = list.filter((i) => i.checked)

  return (
    <div className="shop">
      <form
        className="custom-row"
        onSubmit={(e) => {
          e.preventDefault()
          addManualItem(text)
          setText('')
        }}
      >
        <input className="search" placeholder="Agregar algo a la lista" value={text} onChange={(e) => setText(e.target.value)} />
        <button className="btn-small" type="submit" disabled={!text.trim()}>
          Agregar
        </button>
      </form>

      {ready && list.length === 0 && (
        <p className="empty">Tu lista está vacía. Al guardar una receta, sus ingredientes aparecen aquí.</p>
      )}

      {pending.length > 0 && (
        <>
          <h3 className="group-title">Por comprar ({pending.length})</h3>
          <ul className="shop-list">
            {pending.map((i) => (
              <Row key={i.key} item={i} recipeNames={names(i)} />
            ))}
          </ul>
        </>
      )}

      {done.length > 0 && (
        <>
          <div className="group-line">
            <h3 className="group-title">Comprados ({done.length})</h3>
            <button className="link-btn" onClick={clearChecked}>
              Quitar comprados
            </button>
          </div>
          <ul className="shop-list">
            {done.map((i) => (
              <Row key={i.key} item={i} recipeNames={names(i)} />
            ))}
          </ul>
        </>
      )}

      {list.length > 0 && <TotalBar list={list} pending={pending} state={priceState} />}
    </div>
  )
}
