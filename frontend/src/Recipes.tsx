import { useState } from 'react'
import { GenericPicker, ProductPicker } from './IngredientPickers'
import { getAuthor, publishRecipe, saveAuthor } from './communityApi'
import { shrinkImage, useObjectUrl } from './image'
import Sheet from './Sheet'
import {
  addRecipeToList,
  deleteRecipe,
  ingredientKey,
  itemsOfRecipe,
  removeFromWeek,
  saveRecipe,
  totalQty,
  useStore,
} from './store'
import { formatQty, type Ingredient, type ListItem, MAX_STEPS, newId, qtyStep, type Recipe, UNITS } from './types'

function IngredientIcon({ ing }: { ing: Ingredient }) {
  if (ing.kind === 'generic') {
    return (
      <span className="ing-icon emoji" aria-hidden="true">
        {ing.emoji}
      </span>
    )
  }
  return ing.image ? <img className="ing-icon" src={ing.image} alt="" /> : <span className="ing-icon pick-ph" />
}

function RecipePhoto({ blob, className }: { blob: Blob | null; className: string }) {
  const url = useObjectUrl(blob)
  return url ? <img className={className} src={url} alt="" /> : <div className={`${className} recipe-ph`} aria-hidden="true">🍽️</div>
}

type FormProps = { initial: Recipe | null; onClose: () => void; onSaved: () => void }

function RecipeForm({ initial, onClose, onSaved }: FormProps) {
  const [name, setName] = useState(initial?.name ?? '')
  const [photo, setPhoto] = useState<Blob | null>(initial?.photo ?? null)
  const [ingredients, setIngredients] = useState<Ingredient[]>(initial?.ingredients ?? [])
  const [steps, setSteps] = useState(initial?.steps ?? '')
  const [picker, setPicker] = useState<'product' | 'generic' | null>(null)
  const [photoError, setPhotoError] = useState(false)
  const photoUrl = useObjectUrl(photo)

  const add = (ing: Ingredient) =>
    setIngredients((prev) => {
      const key = ingredientKey(ing)
      const i = prev.findIndex((p) => ingredientKey(p) === key)
      if (i === -1) return [...prev, ing]
      return prev.map((p, n) => (n === i ? { ...p, qty: p.qty + qtyStep(p.kind === 'generic' ? p.unit : 'pza') } : p))
    })

  const change = (index: number, patch: Partial<Ingredient>) =>
    setIngredients((prev) => prev.map((p, n) => (n === index ? ({ ...p, ...patch } as Ingredient) : p)))

  const step = (index: number, dir: 1 | -1) => {
    const ing = ingredients[index]
    const s = qtyStep(ing.kind === 'generic' ? ing.unit : 'pza')
    const qty = ing.qty + dir * s
    if (qty < s) setIngredients((prev) => prev.filter((_, n) => n !== index))
    else change(index, { qty })
  }

  const pickPhoto = async (file: File | undefined) => {
    if (!file) return
    try {
      setPhoto(await shrinkImage(file))
      setPhotoError(false)
    } catch {
      setPhotoError(true)
    }
  }

  const save = () => {
    saveRecipe({
      id: initial?.id ?? newId(),
      name: name.trim(),
      photo,
      ingredients,
      steps: steps.trim() || undefined,
      createdAt: initial?.createdAt ?? Date.now(),
      weekly: initial?.weekly,
      // Editing a recipe from the community does not make it yours to share.
      fromCommunity: initial?.fromCommunity,
    })
    onSaved()
  }

  return (
    <>
      <Sheet
        title={initial ? 'Editar receta' : 'Nueva receta'}
        onClose={onClose}
        footer={
          <button className="btn-primary" disabled={!name.trim()} onClick={save}>
            Guardar receta
          </button>
        }
      >
        <label className="photo-pick">
          {photoUrl ? <img src={photoUrl} alt="Foto de la receta" /> : <span>📷 Agregar foto</span>}
          <input type="file" accept="image/*" onChange={(e) => pickPhoto(e.target.files?.[0])} />
        </label>
        {photoError && <p className="notice">No se pudo usar esa imagen.</p>}
        {photo && (
          <button className="link-btn" onClick={() => setPhoto(null)}>
            Quitar foto
          </button>
        )}

        <label className="field">
          <span>Nombre de la receta</span>
          <input className="search" value={name} onChange={(e) => setName(e.target.value)} placeholder="Ej. Sopa de verduras" />
        </label>

        <h3 className="group-title">Ingredientes</h3>
        {ingredients.length === 0 && <p className="hint">Agrega los productos o ingredientes que necesitas.</p>}
        <ul className="ing-list">
          {ingredients.map((ing, n) => (
            <li key={ingredientKey(ing)} className="ing-row">
              <IngredientIcon ing={ing} />
              <span className="ing-name">{ing.name}</span>
              <div className="stepper">
                <button onClick={() => step(n, -1)} aria-label={`Quitar uno de ${ing.name}`}>
                  −
                </button>
                <span>{formatQty(ing.qty)}</span>
                <button onClick={() => step(n, 1)} aria-label={`Agregar uno de ${ing.name}`}>
                  ＋
                </button>
              </div>
              {ing.kind === 'generic' ? (
                <select
                  className="unit"
                  value={ing.unit}
                  aria-label={`Unidad de ${ing.name}`}
                  onChange={(e) => change(n, { unit: e.target.value })}
                >
                  {UNITS.map((u) => (
                    <option key={u}>{u}</option>
                  ))}
                </select>
              ) : (
                <span className="unit unit-fixed">pza</span>
              )}
            </li>
          ))}
        </ul>

        <div className="add-row">
          <button className="btn-outline" onClick={() => setPicker('product')}>
            ＋ Producto
          </button>
          <button className="btn-outline" onClick={() => setPicker('generic')}>
            ＋ Verdura / otro
          </button>
        </div>

        <label className="field">
          <span>Cómo se hace (opcional)</span>
          <textarea
            className="search"
            value={steps}
            maxLength={MAX_STEPS}
            onChange={(e) => setSteps(e.target.value)}
            placeholder="Ej. 1. Pica la cebolla. 2. Sofríe con aceite…"
          />
        </label>
      </Sheet>

      {picker === 'product' && <ProductPicker current={ingredients} onAdd={add} onClose={() => setPicker(null)} />}
      {picker === 'generic' && <GenericPicker current={ingredients} onAdd={add} onClose={() => setPicker(null)} />}
    </>
  )
}

type DetailProps = {
  recipe: Recipe
  /** Opened from "De la semana": the destructive action there only leaves the week. */
  fromWeek: boolean
  onClose: () => void
  onEdit: () => void
  onAddToList: () => void
  onLeaveWeek: () => void
  onShare: () => void
}

function ShareSheet({ recipe, onClose }: { recipe: Recipe; onClose: () => void }) {
  const [author, setAuthor] = useState(getAuthor())
  const [state, setState] = useState<'idle' | 'sending' | 'done'>('idle')
  const [error, setError] = useState<string | null>(null)

  const publish = async () => {
    setState('sending')
    setError(null)
    try {
      saveAuthor(author.trim())
      await publishRecipe(recipe, author)
      setState('done')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'No se pudo publicar la receta.')
      setState('idle')
    }
  }

  return (
    <Sheet
      compact
      title="Compartir con la comunidad"
      onClose={onClose}
      footer={
        state === 'done' ? (
          <button className="btn-primary" onClick={onClose}>
            Listo
          </button>
        ) : (
          <button className="btn-primary" disabled={state === 'sending'} onClick={publish}>
            {state === 'sending' ? 'Publicando…' : 'Publicar'}
          </button>
        )
      }
    >
      {state === 'done' ? (
        <p className="hint-left">Tu receta ya está en la comunidad. Podrás eliminarla desde la pestaña Comunidad.</p>
      ) : (
        <>
          <p className="hint-left">
            Cualquier persona podrá ver el nombre, la foto, los ingredientes{recipe.steps ? ' y cómo se hace' : ''} de esta receta.
          </p>
          {recipe.photo && (
            <p className="hint-left">
              Antes de publicarla, la foto se envía a un servicio de revisión de imágenes (OpenAI) para comprobar que
              cumple las reglas. Si no las cumple, no se publica.
            </p>
          )}
          <label className="field">
            <span>Tu nombre (opcional)</span>
            <input className="search" value={author} maxLength={40} onChange={(e) => setAuthor(e.target.value)} />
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

function RecipeDetail({ recipe, fromWeek, onClose, onEdit, onAddToList, onLeaveWeek, onShare }: DetailProps) {
  const leaveWeek = onLeaveWeek
  const remove = () => {
    if (window.confirm(`¿Eliminar "${recipe.name}"? También se quitará de la lista de compras.`)) {
      deleteRecipe(recipe.id)
      onClose()
    }
  }
  return (
    <Sheet
      title={recipe.name}
      onClose={onClose}
      footer={
        <div className="foot-stack">
          <button className="btn-primary" disabled={recipe.ingredients.length === 0} onClick={onAddToList}>
            Agregar a la lista
          </button>
          <div className="add-row">
            {fromWeek ? (
              <button className="btn-outline btn-danger" onClick={leaveWeek}>
                Quitar de la semana
              </button>
            ) : (
              <button className="btn-outline btn-danger" onClick={remove}>
                Eliminar receta
              </button>
            )}
            <button className="btn-outline" onClick={onEdit}>
              Editar
            </button>
          </div>
          {recipe.fromCommunity ? (
            <p className="hint">Esta receta viene de la comunidad, así que no se puede volver a compartir.</p>
          ) : (
            <button className="link-btn" disabled={recipe.ingredients.length === 0} onClick={onShare}>
              Compartir con la comunidad
            </button>
          )}
        </div>
      }
    >
      <RecipePhoto blob={recipe.photo} className="detail-photo" />
      {recipe.weekly && !fromWeek && (
        <div className="banner banner-spaced">
          <span>Esta receta está en las de la semana.</span>
          <button onClick={leaveWeek}>Quitar</button>
        </div>
      )}
      <h3 className="group-title">Ingredientes ({recipe.ingredients.length})</h3>
      <ul className="ing-list">
        {recipe.ingredients.map((ing) => (
          <li key={ingredientKey(ing)} className="ing-row">
            <IngredientIcon ing={ing} />
            <span className="ing-name">{ing.name}</span>
            <span className="ing-qty">
              {formatQty(ing.qty)} {ing.kind === 'generic' ? ing.unit : 'pza'}
            </span>
          </li>
        ))}
      </ul>
      {recipe.steps && (
        <>
          <h3 className="group-title">Cómo se hace</h3>
          <p className="steps">{recipe.steps}</p>
        </>
      )}
    </Sheet>
  )
}

function RemoveFromWeekSheet({ recipe, items, onClose, onDone }: { recipe: Recipe; items: ListItem[]; onClose: () => void; onDone: () => void }) {
  const [picked, setPicked] = useState<Set<string>>(() => new Set(items.map((i) => i.key)))

  const toggle = (key: string) =>
    setPicked((prev) => {
      const next = new Set(prev)
      if (!next.delete(key)) next.add(key)
      return next
    })

  const confirm = () => {
    removeFromWeek(recipe.id, [...picked])
    onDone()
  }

  return (
    <Sheet
      compact
      title="Quitar de la semana"
      onClose={onClose}
      footer={
        <button className="btn-primary" onClick={confirm}>
          {picked.size === 0 ? 'Quitar solo de la semana' : `Quitar y borrar ${picked.size} de la lista`}
        </button>
      }
    >
      <p className="hint-left">
        Estos artículos de tu lista vienen de esta receta. Marca los que quieres borrar; los demás se quedan en la lista.
      </p>
      <ul className="ing-list">
        {items.map((item) => {
          const mine = item.sources[recipe.id]
          const left = totalQty(item) - mine
          return (
            <li key={item.key}>
              <label className="ing-row pick-check">
                <input type="checkbox" checked={picked.has(item.key)} onChange={() => toggle(item.key)} />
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
                  <span className="ing-name">
                    {item.name}
                    {item.checked ? ' (comprado)' : ''}
                  </span>
                  <small>
                    {left > 0
                      ? `Quita ${formatQty(mine)} ${item.unit}; quedan ${formatQty(left)} por otras recetas`
                      : `Quita ${formatQty(mine)} ${item.unit} y sale de la lista`}
                  </small>
                </span>
              </label>
            </li>
          )
        })}
      </ul>
    </Sheet>
  )
}

type AddProps = { recipe: Recipe; onClose: () => void; onDone: () => void }

function AddToListSheet({ recipe, onClose, onDone }: AddProps) {
  const [mode, setMode] = useState<'all' | 'pick'>('all')
  const [picked, setPicked] = useState<Set<string>>(new Set())

  const toggle = (key: string) =>
    setPicked((prev) => {
      const next = new Set(prev)
      if (!next.delete(key)) next.add(key)
      return next
    })

  const chosen = mode === 'all' ? recipe.ingredients : recipe.ingredients.filter((i) => picked.has(ingredientKey(i)))

  const confirm = () => {
    addRecipeToList(recipe.id, chosen)
    onDone()
  }

  return (
    <Sheet
      compact
      title="Agregar a la lista"
      onClose={onClose}
      footer={
        <button className="btn-primary" disabled={chosen.length === 0} onClick={confirm}>
          {chosen.length === recipe.ingredients.length ? 'Agregar todos' : `Agregar ${chosen.length}`}
        </button>
      }
    >
      <div className="choice-group" role="radiogroup" aria-label="Qué artículos agregar">
        <label className="choice-row">
          <input type="radio" name="mode" checked={mode === 'all'} onChange={() => setMode('all')} />
          <span>Todos los artículos ({recipe.ingredients.length})</span>
        </label>
        <label className="choice-row">
          <input type="radio" name="mode" checked={mode === 'pick'} onChange={() => setMode('pick')} />
          <span>Seleccionar los que necesito</span>
        </label>
      </div>

      {mode === 'pick' && (
        <ul className="ing-list">
          {recipe.ingredients.map((ing) => {
            const key = ingredientKey(ing)
            return (
              <li key={key}>
                <label className="ing-row pick-check">
                  <input type="checkbox" checked={picked.has(key)} onChange={() => toggle(key)} />
                  <IngredientIcon ing={ing} />
                  <span className="ing-name">{ing.name}</span>
                  <span className="ing-qty">
                    {formatQty(ing.qty)} {ing.kind === 'generic' ? ing.unit : 'pza'}
                  </span>
                </label>
              </li>
            )
          })}
        </ul>
      )}
    </Sheet>
  )
}

export default function Recipes({ onOpenList }: { onOpenList: () => void }) {
  const { recipes, list, ready } = useStore()
  const [leaving, setLeaving] = useState(false)
  const [sharing, setSharing] = useState(false)
  const [tab, setTab] = useState<'all' | 'week'>('all')
  const [form, setForm] = useState<{ initial: Recipe | null } | null>(null)
  const [openId, setOpenId] = useState<string | null>(null)
  const [adding, setAdding] = useState(false)
  const [justAdded, setJustAdded] = useState(false)

  const opened = recipes.find((r) => r.id === openId) ?? null
  const shown = tab === 'week' ? recipes.filter((r) => r.weekly) : recipes

  return (
    <div>
      <div className="seg" role="tablist" aria-label="Recetas">
        <button role="tab" aria-selected={tab === 'all'} onClick={() => setTab('all')}>
          Todas
        </button>
        <button role="tab" aria-selected={tab === 'week'} onClick={() => setTab('week')}>
          De la semana
        </button>
      </div>

      {justAdded && (
        <div className="banner" role="status">
          <span>Agregado a la lista de compras.</span>
          <button onClick={onOpenList}>Ver lista</button>
        </div>
      )}

      {ready && shown.length === 0 && (
        <p className="empty">
          {tab === 'week'
            ? 'Aún no tienes recetas de la semana. Abre una receta y toca "Agregar a la lista".'
            : 'Aún no tienes recetas. Toca ＋ para crear la primera.'}
        </p>
      )}

      <ul className="recipe-grid">
        {shown.map((r) => (
          <li key={r.id}>
            <button className="recipe-card" onClick={() => setOpenId(r.id)}>
              <RecipePhoto blob={r.photo} className="recipe-photo" />
              <span className="recipe-name">{r.name}</span>
              <span className="recipe-meta">
                {r.ingredients.length} ingredientes{r.weekly && tab === 'all' ? ' · esta semana' : ''}
              </span>
            </button>
          </li>
        ))}
      </ul>

      {tab === 'all' && (
        <button
          className="fab"
          onClick={() => {
            setJustAdded(false)
            setForm({ initial: null })
          }}
          aria-label="Nueva receta"
        >
          ＋
        </button>
      )}

      {opened && sharing && <ShareSheet recipe={opened} onClose={() => setSharing(false)} />}

      {opened && !form && !adding && !leaving && !sharing && (
        <RecipeDetail
          recipe={opened}
          fromWeek={tab === 'week'}
          onClose={() => setOpenId(null)}
          onEdit={() => setForm({ initial: opened })}
          onAddToList={() => setAdding(true)}
          onShare={() => setSharing(true)}
          onLeaveWeek={() => {
            // Nothing on the list came from this recipe: no question to ask.
            if (itemsOfRecipe(list, opened.id).length === 0) {
              removeFromWeek(opened.id)
              setOpenId(null)
            } else {
              setLeaving(true)
            }
          }}
        />
      )}

      {opened && leaving && (
        <RemoveFromWeekSheet
          recipe={opened}
          items={itemsOfRecipe(list, opened.id)}
          onClose={() => setLeaving(false)}
          onDone={() => {
            setLeaving(false)
            setOpenId(null)
          }}
        />
      )}

      {opened && adding && (
        <AddToListSheet
          recipe={opened}
          onClose={() => setAdding(false)}
          onDone={() => {
            setAdding(false)
            setOpenId(null)
            setTab('week')
            setJustAdded(true)
          }}
        />
      )}

      {form && (
        <RecipeForm
          initial={form.initial}
          onClose={() => setForm(null)}
          onSaved={() => {
            setForm(null)
            setOpenId(null)
          }}
        />
      )}
    </div>
  )
}
