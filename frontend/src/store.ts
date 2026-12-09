import { useSyncExternalStore } from 'react'
import { getSettings } from './settings'
import * as storage from './storage'
import { type Ingredient, type ListItem, MANUAL, type Recipe } from './types'

type State = { ready: boolean; recipes: Recipe[]; list: ListItem[] }

let state: State = { ready: false, recipes: [], list: [] }
const listeners = new Set<() => void>()

function set(next: Partial<State>) {
  state = { ...state, ...next }
  listeners.forEach((l) => l())
}

export const getData = () => ({ recipes: state.recipes, list: state.list })

export function useStore(): State {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb)
      return () => listeners.delete(cb)
    },
    () => state,
  )
}

// Storage can be unavailable (private mode, blocked data). The app keeps working in memory.
function persist(p: Promise<unknown>) {
  p.catch((e) => console.warn('No se pudo guardar en el dispositivo', e))
}

export async function initStore() {
  try {
    const [recipes, list] = await Promise.all([
      storage.getAll<Recipe>('recipes'),
      storage.getAll<ListItem>('list'),
    ])
    recipes.sort((a, b) => b.createdAt - a.createdAt)
    set({ ready: true, recipes, list })
    purgeOldChecked()
  } catch (e) {
    console.warn('No se pudo leer el almacenamiento del dispositivo', e)
    set({ ready: true })
  }
}

export const ingredientKey = (i: Ingredient) =>
  i.kind === 'product' ? `p:${i.productId}` : `g:${i.name.trim().toLowerCase()}|${i.unit}`

function toItem(key: string, i: Ingredient, sources: Record<string, number>): ListItem {
  return i.kind === 'product'
    ? { key, kind: 'product', name: i.name, image: i.image, productId: i.productId, unit: 'pza', checked: false, sources }
    : { key, kind: 'generic', name: i.name, emoji: i.emoji, unit: i.unit, checked: false, sources }
}

/** Replace what `sourceId` contributes to the list with `ingredients`. Checked state is kept. */
function applySource(list: ListItem[], sourceId: string, ingredients: Ingredient[]): ListItem[] {
  const wanted = new Map<string, { ing: Ingredient; qty: number }>()
  for (const ing of ingredients) {
    const key = ingredientKey(ing)
    const prev = wanted.get(key)
    wanted.set(key, { ing, qty: (prev?.qty ?? 0) + ing.qty })
  }

  const next: ListItem[] = []
  for (const item of list) {
    const sources = { ...item.sources }
    const w = wanted.get(item.key)
    if (w) {
      sources[sourceId] = w.qty
      wanted.delete(item.key)
    } else {
      delete sources[sourceId]
    }
    if (Object.keys(sources).length > 0) next.push({ ...item, sources })
  }
  for (const [key, w] of wanted) next.push(toItem(key, w.ing, { [sourceId]: w.qty }))
  return next
}

function setList(list: ListItem[]) {
  set({ list })
  persist(storage.replaceAll('list', list))
}

/** Adds `ingredients` to the list on behalf of `sourceId` without touching anything else. */
function mergeSource(list: ListItem[], sourceId: string, ingredients: Ingredient[]): ListItem[] {
  const wanted = new Map<string, { ing: Ingredient; qty: number }>()
  for (const ing of ingredients) {
    const key = ingredientKey(ing)
    wanted.set(key, { ing, qty: (wanted.get(key)?.qty ?? 0) + ing.qty })
  }
  const next = list.map((item) => {
    const w = wanted.get(item.key)
    if (!w) return item
    wanted.delete(item.key)
    // Setting (not adding) keeps this idempotent: adding the same recipe twice does not double it.
    return { ...item, sources: { ...item.sources, [sourceId]: w.qty }, checked: false }
  })
  for (const [key, w] of wanted) next.push(toItem(key, w.ing, { [sourceId]: w.qty }))
  return next
}

/** Saves a recipe. It does not touch the shopping list. */
export function saveRecipe(recipe: Recipe) {
  const exists = state.recipes.some((r) => r.id === recipe.id)
  const recipes = exists
    ? state.recipes.map((r) => (r.id === recipe.id ? recipe : r))
    : [recipe, ...state.recipes]
  set({ recipes })
  persist(storage.put('recipes', recipe))
}

function updateRecipe(id: string, patch: Partial<Recipe>) {
  const current = state.recipes.find((r) => r.id === id)
  if (!current) return
  const updated = { ...current, ...patch }
  set({ recipes: state.recipes.map((r) => (r.id === id ? updated : r)) })
  persist(storage.put('recipes', updated))
}

/** Puts the chosen ingredients on the list and moves the recipe to "de la semana". */
export function addRecipeToList(recipeId: string, ingredients: Ingredient[]) {
  setList(mergeSource(state.list, recipeId, ingredients))
  updateRecipe(recipeId, { weekly: true })
}

/** List items that this recipe contributes to. */
export function itemsOfRecipe(list: ListItem[], recipeId: string): ListItem[] {
  return list.filter((i) => recipeId in i.sources)
}

/**
 * Takes the recipe out of "de la semana". For the chosen list items only this recipe's share is
 * removed, so what other recipes (or manual entries) need stays; an item with no share left goes away.
 */
export function removeFromWeek(recipeId: string, itemKeys: string[] = []) {
  if (itemKeys.length > 0) {
    const chosen = new Set(itemKeys)
    const next: ListItem[] = []
    for (const item of state.list) {
      if (!chosen.has(item.key)) {
        next.push(item)
        continue
      }
      const sources = { ...item.sources }
      delete sources[recipeId]
      if (Object.keys(sources).length > 0) next.push({ ...item, sources })
    }
    setList(next)
  }
  updateRecipe(recipeId, { weekly: false })
}

export function deleteRecipe(id: string) {
  set({ recipes: state.recipes.filter((r) => r.id !== id) })
  persist(storage.remove('recipes', id))
  setList(applySource(state.list, id, []))
}

export function totalQty(item: ListItem): number {
  return Object.values(item.sources).reduce((a, b) => a + b, 0)
}

export function toggleItem(key: string) {
  setList(
    state.list.map((i) =>
      i.key === key ? { ...i, checked: !i.checked, checkedAt: i.checked ? undefined : Date.now() } : i,
    ),
  )
}

const DAY = 24 * 60 * 60 * 1000

/** Drops bought items older than the configured number of days. */
export function purgeOldChecked() {
  const days = getSettings().autoClearDays
  if (days === 0) return
  const limit = Date.now() - days * DAY
  const next = state.list.filter((i) => !(i.checked && i.checkedAt !== undefined && i.checkedAt < limit))
  if (next.length !== state.list.length) setList(next)
}

/** Empties "de la semana"; optionally clears bought items from the list too. */
export function startNewWeek(clearBought: boolean) {
  const recipes = state.recipes.map((r) => (r.weekly ? { ...r, weekly: false } : r))
  set({ recipes })
  persist(storage.replaceAll('recipes', recipes))
  if (clearBought) clearChecked()
}

/** Replaces everything on the device (restoring a backup, or wiping with empty arrays). */
export function replaceAllData(recipes: Recipe[], list: ListItem[]) {
  recipes.sort((a, b) => b.createdAt - a.createdAt)
  set({ recipes, list })
  persist(storage.replaceAll('recipes', recipes))
  persist(storage.replaceAll('list', list))
}

export function removeItem(key: string) {
  setList(state.list.filter((i) => i.key !== key))
}

export function clearChecked() {
  setList(state.list.filter((i) => !i.checked))
}

export function addManualItem(name: string) {
  const clean = name.trim()
  if (!clean) return
  const ing: Ingredient = { kind: 'generic', name: clean, emoji: '🛒', qty: 1, unit: 'pza' }
  const key = ingredientKey(ing)
  const existing = state.list.find((i) => i.key === key)
  if (existing) {
    const sources = { ...existing.sources, [MANUAL]: (existing.sources[MANUAL] ?? 0) + 1 }
    setList(state.list.map((i) => (i.key === key ? { ...i, sources, checked: false } : i)))
  } else {
    setList([...state.list, toItem(key, ing, { [MANUAL]: 1 })])
  }
}
