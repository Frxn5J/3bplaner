import { useEffect, useState } from 'react'
import {
  type CommunityDetail,
  type CommunitySort,
  type CommunitySummary,
  deleteCommunityRecipe,
  fetchPhotoBlob,
  getRecipe,
  type LikeState,
  likeRecipe,
  listRecipes,
  photoUrl,
  type ReportReason,
  reportRecipe,
  unlikeRecipe,
} from './communityApi'
import { GenericPicker, ProductPicker } from './IngredientPickers'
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

/** A count with a small symbol: sighted people see "♥ 14", a screen reader says "14 me gusta". */
function Stat({ symbol, n, label }: { symbol: string; n: number; label: string }) {
  return (
    <>
      {' · '}
      <span aria-hidden="true">
        {symbol} {n}
      </span>
      <span className="sr-only">
        {n} {label}
      </span>
    </>
  )
}

const REASONS: { id: ReportReason; label: string }[] = [
  { id: 'ofensivo', label: 'Contenido ofensivo' },
  { id: 'spam', label: 'Spam o publicidad' },
  { id: 'personal', label: 'Datos personales' },
  { id: 'otro', label: 'Otro motivo' },
]

function ReportSheet({ id, onClose }: { id: number; onClose: () => void }) {
  const [reason, setReason] = useState<ReportReason>('ofensivo')
  const [state, setState] = useState<'idle' | 'sending' | 'done'>('idle')
  const [error, setError] = useState<string | null>(null)

  const send = async () => {
    setState('sending')
    setError(null)
    try {
      await reportRecipe(id, reason)
      setState('done')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'No se pudo enviar el reporte.')
      setState('idle')
    }
  }

  return (
    <Sheet
      compact
      title="Reportar receta"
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
          Gracias. Revisaremos esta receta.
        </p>
      ) : (
        <>
          <p className="hint-left">Cuéntanos qué tiene de malo. Si varias personas la reportan, se oculta mientras la revisamos.</p>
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

type DetailProps = {
  id: number
  onClose: () => void
  onChanged: () => void
  onSaved: () => void
  /** So the list behind shows the new count without reloading. */
  onLiked: (id: number, state: LikeState) => void
}

function CommunityRecipe({ id, onClose, onChanged, onSaved, onLiked }: DetailProps) {
  const [recipe, setRecipe] = useState<CommunityDetail | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [reporting, setReporting] = useState(false)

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
      saveRecipe({
        id: newId(),
        name: recipe.name,
        photo,
        ingredients: recipe.ingredients,
        steps: recipe.steps ?? undefined,
        createdAt: Date.now(),
        // A copy for your own use: it cannot be published again.
        fromCommunity: true,
      })
      onSaved()
    } catch {
      setError('No se pudo guardar la receta.')
      setBusy(false)
    }
  }

  const toggleLike = async () => {
    if (!recipe) return
    setBusy(true)
    setError(null)
    try {
      const state = await (recipe.liked ? unlikeRecipe(id) : likeRecipe(id))
      setRecipe({ ...recipe, ...state })
      onLiked(id, state)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'No se pudo guardar tu me gusta.')
    } finally {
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
    <>
    <Sheet
      title={recipe?.name ?? 'Receta'}
      onClose={onClose}
      footer={
        recipe && (
          <div className="foot-stack">
            <button className="btn-primary" disabled={busy} onClick={save}>
              Guardar en mis recetas
            </button>
            {!recipe.mine && (
              <button className="btn-outline" disabled={busy} aria-pressed={recipe.liked} onClick={toggleLike}>
                <span aria-hidden="true">{recipe.liked ? '♥' : '♡'}</span> Me gusta · {recipe.likes}
              </button>
            )}
            {!recipe.mine && (
              <button className="link-btn" disabled={busy} onClick={() => setReporting(true)}>
                Reportar receta
              </button>
            )}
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
          <p className="by">
            {recipe.author ? `Por ${recipe.author}` : 'Receta anónima'}
            <Stat symbol="♥" n={recipe.likes} label="me gusta" />
            <Stat symbol="👁" n={recipe.views} label={recipe.views === 1 ? 'vista' : 'vistas'} />
          </p>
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
          {recipe.steps && (
            <>
              <h3 className="group-title">Cómo se hace</h3>
              <p className="steps">{recipe.steps}</p>
            </>
          )}
        </>
      )}
    </Sheet>
    {reporting && <ReportSheet id={id} onClose={() => setReporting(false)} />}
    </>
  )
}

const SORTS: { id: CommunitySort; label: string }[] = [
  { id: 'new', label: 'Nuevas' },
  { id: 'views', label: 'Más vistas' },
  { id: 'likes', label: 'Más gustadas' },
]

// The server takes up to this many of each when leaving things out.
const MAX_BY_NAME = 10
const MAX_PRODUCTS = 30

const excludedKey = (i: Ingredient) => (i.kind === 'product' ? `p:${i.productId}` : `g:${i.name.toLowerCase()}`)

const short = (text: string) => (text.length > 22 ? `${text.slice(0, 21)}…` : text)

/** Choose what you do not want to see: recipes that have any of it are left out of the list. */
function ExcludeSheet({
  excluded,
  onChange,
  onClose,
}: {
  excluded: Ingredient[]
  onChange: (next: Ingredient[]) => void
  onClose: () => void
}) {
  const [picker, setPicker] = useState<'product' | 'generic' | null>(null)
  const [notice, setNotice] = useState<string | null>(null)

  // Tapping something already chosen takes it back out.
  const toggle = (ing: Ingredient) => {
    const key = excludedKey(ing)
    if (excluded.some((e) => excludedKey(e) === key)) {
      setNotice(null)
      onChange(excluded.filter((e) => excludedKey(e) !== key))
      return
    }
    // A comma would split a name in two on its way to the server.
    const picked: Ingredient = ing.kind === 'generic' ? { ...ing, name: ing.name.replace(/,/g, ' ').trim() } : ing
    if (picked.name === '') return
    const count = excluded.filter((e) => e.kind === picked.kind).length
    if (count >= (picked.kind === 'product' ? MAX_PRODUCTS : MAX_BY_NAME)) {
      setNotice(`Puedes descartar hasta ${MAX_PRODUCTS} productos y ${MAX_BY_NAME} ingredientes por nombre.`)
      return
    }
    setNotice(null)
    onChange([...excluded, picked])
  }

  return (
    <>
      <Sheet
        title="Excluir ingredientes"
        onClose={onClose}
        footer={
          <div className="foot-stack">
            <button className="btn-primary" onClick={onClose}>
              Ver recetas
            </button>
            {excluded.length > 0 && (
              <button className="link-btn" onClick={() => onChange([])}>
                Quitar todos
              </button>
            )}
          </div>
        }
      >
        <p className="hint-left">No verás las recetas que tengan lo que descartes aquí.</p>
        {excluded.length === 0 ? (
          <p className="hint">Todavía no descartas nada.</p>
        ) : (
          <ul className="ing-list">
            {excluded.map((ing) => (
              <li key={excludedKey(ing)} className="ing-row">
                <Icon ing={ing} />
                <span className="ing-name">{ing.name}</span>
                <button className="link-btn" onClick={() => toggle(ing)} aria-label={`Dejar de descartar ${ing.name}`}>
                  Quitar
                </button>
              </li>
            ))}
          </ul>
        )}
        {notice && (
          <p className="notice" role="status">
            {notice}
          </p>
        )}
        <div className="add-row">
          <button className="btn-outline" onClick={() => setPicker('product')}>
            ＋ Producto
          </button>
          <button className="btn-outline" onClick={() => setPicker('generic')}>
            ＋ Verdura / otro
          </button>
        </div>
      </Sheet>

      {picker === 'product' && (
        <ProductPicker
          title="Descartar producto"
          mark="✕"
          current={excluded}
          onAdd={toggle}
          onClose={() => setPicker(null)}
        />
      )}
      {picker === 'generic' && (
        <GenericPicker
          title="Descartar ingrediente"
          mark="✕"
          current={excluded}
          onAdd={toggle}
          onClose={() => setPicker(null)}
        />
      )}
    </>
  )
}

function RecipesTab({ onSaved }: { onSaved: () => void }) {
  const [search, setSearch] = useState('')
  const [query, setQuery] = useState('')
  const [excluded, setExcluded] = useState<Ingredient[]>([])
  const [filtering, setFiltering] = useState(false)
  const [sort, setSort] = useState<CommunitySort>('new')
  const [page, setPage] = useState(1)
  const [items, setItems] = useState<CommunitySummary[]>([])
  const [total, setTotal] = useState(0)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [openId, setOpenId] = useState<number | null>(null)
  const [reload, setReload] = useState(0)
  const [saved, setSaved] = useState(false)

  // What goes to the server: names, and catalog products by id.
  const words = excluded.flatMap((i) => (i.kind === 'generic' ? [i.name] : [])).join(',')
  const products = excluded.flatMap((i) => (i.kind === 'product' ? [String(i.productId)] : [])).join(',')

  const changeExcluded = (next: Ingredient[]) => {
    setExcluded(next)
    setPage(1)
  }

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
    listRecipes(page, query, sort, { words, products }, ctrl.signal)
      .then((data) => {
        // Counts change while people browse, so a recipe can move to the next page: show it once.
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
  }, [page, query, sort, words, products, reload])

  return (
    <div>
      <input
        className="search"
        type="search"
        placeholder="Buscar recetas"
        value={search}
        onChange={(e) => setSearch(e.target.value)}
      />

      <div className="chips chips-sub" role="group" aria-label="Filtrar recetas">
        <button className="chip" data-active={excluded.length > 0} onClick={() => setFiltering(true)}>
          <span aria-hidden="true">🚫</span> Excluir ingredientes{excluded.length > 0 ? ` (${excluded.length})` : ''}
        </button>
        {excluded.map((ing) => (
          <button
            key={excludedKey(ing)}
            className="chip"
            aria-label={`Dejar de descartar ${ing.name}`}
            onClick={() => changeExcluded(excluded.filter((e) => excludedKey(e) !== excludedKey(ing)))}
          >
            {short(ing.name)} ✕
          </button>
        ))}
      </div>

      <div className="chips chips-sub" role="group" aria-label="Ordenar recetas">
        {SORTS.map((s) => (
          <button
            key={s.id}
            className="chip"
            aria-pressed={sort === s.id}
            onClick={() => {
              setSort(s.id)
              setPage(1)
            }}
          >
            {s.label}
          </button>
        ))}
      </div>

      {saved && (
        <div className="banner banner-spaced" role="status">
          <span>Receta guardada en tus recetas.</span>
          <button onClick={onSaved}>Ver mis recetas</button>
        </div>
      )}

      {error && <p className="notice">{error}</p>}
      {!error && !loading && items.length === 0 && (
        <p className="empty">
          {query || excluded.length > 0
            ? 'No hay recetas que cumplan esos filtros.'
            : 'Aún no hay recetas en la comunidad. Comparte la primera desde una de tus recetas.'}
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
                {r.ingredient_count} ingredientes
                {r.likes > 0 && <Stat symbol="♥" n={r.likes} label="me gusta" />}
                {r.views > 0 && <Stat symbol="👁" n={r.views} label={r.views === 1 ? 'vista' : 'vistas'} />}
                {r.mine ? ' · tuya' : ''}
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

      {filtering && <ExcludeSheet excluded={excluded} onChange={changeExcluded} onClose={() => setFiltering(false)} />}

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
          onLiked={(id, state) => setItems((prev) => prev.map((r) => (r.id === id ? { ...r, ...state } : r)))}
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
