import { shrinkImage } from './image'
import type { Ingredient, Recipe } from './types'

const TOKEN_KEY = '3bplaner:owner'
const AUTHOR_KEY = '3bplaner:author'

let memoryToken: string | null = null

/** Anonymous per-device id. The server keeps only its hash; it is what lets you delete your own posts. */
export function ownerToken(): string {
  try {
    let token = localStorage.getItem(TOKEN_KEY)
    if (!token) {
      token = randomToken()
      localStorage.setItem(TOKEN_KEY, token)
    }
    return token
  } catch {
    memoryToken ??= randomToken()
    return memoryToken
  }
}

function randomToken(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(24))
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')
}

export const getAuthor = () => {
  try {
    return localStorage.getItem(AUTHOR_KEY) ?? ''
  } catch {
    return ''
  }
}

export const saveAuthor = (name: string) => {
  try {
    localStorage.setItem(AUTHOR_KEY, name)
  } catch {
    // Not remembered next time; nothing else depends on it.
  }
}

export type CommunitySummary = {
  id: number
  name: string
  author: string | null
  created_at: string
  ingredient_count: number
  has_photo: boolean
  mine: boolean
}

export type CommunityDetail = Omit<CommunitySummary, 'ingredient_count'> & { ingredients: Ingredient[] }

export type CommunityPage = { items: CommunitySummary[]; total: number; page: number; per_page: number }

export const photoUrl = (id: number) => `/api/community/recipes/${id}/photo`

export async function request<T>(url: string, init: RequestInit = {}): Promise<T> {
  let res: Response
  try {
    res = await fetch(url, { ...init, headers: { 'X-Owner-Token': ownerToken(), ...init.headers } })
  } catch (e) {
    if (e instanceof DOMException && e.name === 'AbortError') throw e
    throw new Error('No hay conexión con el servidor.')
  }
  if (!res.ok) {
    const body = await res.json().catch(() => null)
    throw new Error(body?.error ?? `Error ${res.status}`)
  }
  return res.status === 204 ? (undefined as T) : res.json()
}

export const listRecipes = (page: number, q: string, signal?: AbortSignal) => {
  const params = new URLSearchParams({ page: String(page), per_page: '20' })
  if (q) params.set('q', q)
  return request<CommunityPage>(`/api/community/recipes?${params}`, { signal })
}

export const getRecipe = (id: number, signal?: AbortSignal) =>
  request<CommunityDetail>(`/api/community/recipes/${id}`, { signal })

export const deleteCommunityRecipe = (id: number) =>
  request<void>(`/api/community/recipes/${id}`, { method: 'DELETE' })

function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve((reader.result as string).split(',')[1])
    reader.onerror = () => reject(reader.error)
    reader.readAsDataURL(blob)
  })
}

/** Products travel as ids only; the server fills in their name and picture from the catalog. */
function toPayload(i: Ingredient) {
  return i.kind === 'product'
    ? { kind: 'product', productId: i.productId, qty: i.qty }
    : { kind: 'generic', name: i.name, emoji: i.emoji, qty: i.qty, unit: i.unit }
}

export async function publishRecipe(recipe: Recipe, author: string): Promise<number> {
  // Smaller than the copy kept on the device: the server accepts photos up to 400 KB.
  const photo = recipe.photo ? await blobToBase64(await shrinkImage(recipe.photo, 800, 0.72)) : null
  const { id } = await request<{ id: number }>('/api/community/recipes', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      name: recipe.name,
      author: author.trim() || null,
      ingredients: recipe.ingredients.map(toPayload),
      photo,
    }),
  })
  return id
}

export async function fetchPhotoBlob(id: number): Promise<Blob | null> {
  const res = await fetch(photoUrl(id))
  return res.ok ? res.blob() : null
}
