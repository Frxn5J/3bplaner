import { useEffect, useState } from 'react'
import {
  type CommunityDetail,
  type CommunitySummary,
  deleteCommunityRecipe,
  fetchPhotoBlob,
  getRecipe,
  listRecipes,
  photoUrl,
} from './communityApi'
import Sheet from './Sheet'
import { saveRecipe } from './store'
import { formatQty, type Ingredient, newId } from './types'

function Icon({ ing }: { ing: Ingredient }) {
  if (ing.kind === 'generic') {
    return (
      <span className="ing-icon emoji" aria-hidden="true">
        {ing.emoji}
      </span>
    )
  }
  return ing.image ? <img className="ing-icon" src={ing.image} alt="" /> : <span className="ing-icon pick-ph" />
}

function Photo({ id, has, className }: { id: number; has: boolean; className: string }) {
  return has ? (
    <img className={className} src={photoUrl(id)} alt="" loading="lazy" />
  ) : (
    <div className={`${className} recipe-ph`} aria-hidden="true">
      🍽️
    </div>
  )
}

type DetailProps = { id: number; onClose: () => void; onChanged: () => void; onSaved: () => void }

function CommunityRecipe({ id, onClose, onChanged, onSaved }: DetailProps) {
  const [recipe, setRecipe] = useState<CommunityDetail | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    const ctrl = new AbortController()
    getRecipe(id, ctrl.signal)
      .then(setRecipe)
      .catch((e) => e.name !== 'AbortError' && setError(e.message))
    return () => ctrl.abort()
  }, [id])

  const save = async () => {
    if (!recipe) return
    setBusy(true)
    setError(null)
    try {
      const photo = recipe.has_photo ? await fetchPhotoBlob(recipe.id) : null
      saveRecipe({ id: newId(), name: recipe.name, photo, ingredients: recipe.ingredients, createdAt: Date.now() })
      onSaved()
    } catch {
      setError('No se pudo guardar la receta.')
      setBusy(false)
    }
  }

  const remove = async () => {
    if (!window.confirm('¿Eliminar esta receta de la comunidad? Ya no la verá nadie.')) return
    setBusy(true)
    setError(null)
    try {
      await deleteCommunityRecipe(id)
      onChanged()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'No se pudo eliminar.')
      setBusy(false)
    }
  }

  return (
    <Sheet
      title={recipe?.name ?? 'Receta'}
      onClose={onClose}
      footer={
        recipe && (
          <div className="foot-stack">
            <button className="btn-primary" disabled={busy} onClick={save}>
              Guardar en mis recetas
            </button>
            {recipe.mine && (
              <button className="btn-outline btn-danger" disabled={busy} onClick={remove}>
                Eliminar de la comunidad
              </button>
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
      {!recipe && !error && <p className="notice">Cargando…</p>}
      {recipe && (
        <>
          <Photo id={recipe.id} has={recipe.has_photo} className="detail-photo" />
          <p className="by">{recipe.author ? `Por ${recipe.author}` : 'Receta anónima'}</p>
          <h3 className="group-title">Ingredientes ({recipe.ingredients.length})</h3>
          <ul className="ing-list">
            {recipe.ingredients.map((ing, n) => (
              <li key={n} className="ing-row">
                <Icon ing={ing} />
                <span className="ing-name">{ing.name}</span>
                <span className="ing-qty">
                  {formatQty(ing.qty)} {ing.kind === 'generic' ? ing.unit : 'pza'}
                </span>
              </li>
            ))}
          </ul>
        </>
      )}
    </Sheet>
  )
}

function RecipesTab({ onSaved }: { onSaved: () => void }) {
  const [search, setSearch] = useState('')
  const [query, setQuery] = useState('')
  const [page, setPage] = useState(1)
  const [items, setItems] = useState<CommunitySummary[]>([])
  const [total, setTotal] = useState(0)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [openId, setOpenId] = useState<number | null>(null)
  const [reload, setReload] = useState(0)
  const [saved, setSaved] = useState(false)

  useEffect(() => {
    const t = setTimeout(() => {
      setQuery(search.trim())
      setPage(1)
    }, 300)
    return () => clearTimeout(t)
  }, [search])

  useEffect(() => {
    const ctrl = new AbortController()
    setLoading(true)
    listRecipes(page, query, ctrl.signal)
      .then((data) => {
        setItems((prev) => (page === 1 ? data.items : [...prev, ...data.items]))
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
  }, [page, query, reload])

  return (
    <div>
      <input
        className="search"
        type="search"
        placeholder="Buscar recetas"
        value={search}
        onChange={(e) => setSearch(e.target.value)}
      />

      {saved && (
        <div className="banner banner-spaced" role="status">
          <span>Receta guardada en tus recetas.</span>
          <button onClick={onSaved}>Ver mis recetas</button>
        </div>
      )}

      {error && <p className="notice">{error}</p>}
      {!error && !loading && items.length === 0 && (
        <p className="empty">
          {query ? 'No hay recetas con ese nombre.' : 'Aún no hay recetas en la comunidad. Comparte la primera desde una de tus recetas.'}
        </p>
      )}

      <ul className="recipe-grid recipe-grid-top">
        {items.map((r) => (
          <li key={r.id}>
            <button className="recipe-card" onClick={() => setOpenId(r.id)}>
              <Photo id={r.id} has={r.has_photo} className="recipe-photo" />
              <span className="recipe-name">{r.name}</span>
              <span className="recipe-meta">
                {r.author ? `${r.author} · ` : ''}
                {r.ingredient_count} ingredientes{r.mine ? ' · tuya' : ''}
              </span>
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
        <CommunityRecipe
          id={openId}
          onClose={() => setOpenId(null)}
          onChanged={() => {
            setOpenId(null)
            setPage(1)
            setReload((n) => n + 1)
          }}
          onSaved={() => {
            setOpenId(null)
            setSaved(true)
          }}
        />
      )}
    </div>
  )
}

type CommunityTab = 'recetas'

const TABS: { id: CommunityTab; label: string }[] = [{ id: 'recetas', label: 'Recetas' }]

export default function Community({ onOpenMyRecipes }: { onOpenMyRecipes: () => void }) {
  const [tab, setTab] = useState<CommunityTab>('recetas')
  return (
    <div>
      <div className="seg seg-1" role="tablist" aria-label="Comunidad">
        {TABS.map((t) => (
          <button key={t.id} role="tab" aria-selected={tab === t.id} onClick={() => setTab(t.id)}>
            {t.label}
          </button>
        ))}
      </div>
      {tab === 'recetas' && <RecipesTab onSaved={onOpenMyRecipes} />}
    </div>
  )
}
