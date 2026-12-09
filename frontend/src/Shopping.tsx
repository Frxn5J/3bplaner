import { useState } from 'react'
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

export default function Shopping() {
  const { list, recipes, ready } = useStore()
  const [text, setText] = useState('')

  const names = (item: ListItem) =>
    Object.keys(item.sources)
      .map((id) => recipes.find((r) => r.id === id)?.name)
      .filter((n): n is string => Boolean(n))

  const pending = list.filter((i) => !i.checked)
  const done = list.filter((i) => i.checked)

  return (
    <div>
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
    </div>
  )
}
