import { getSettings, sanitize, updateSettings } from './settings'
import { getData, replaceAllData } from './store'
import type { Ingredient, ListItem, Recipe } from './types'

const APP = '3bplaner'
const VERSION = 1

type StoredRecipe = Omit<Recipe, 'photo'> & { photo: string | null }

type BackupFile = {
  app: typeof APP
  version: typeof VERSION
  exportedAt: string
  settings: unknown
  recipes: StoredRecipe[]
  list: ListItem[]
}

function blobToDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(reader.result as string)
    reader.onerror = () => reject(reader.error)
    reader.readAsDataURL(blob)
  })
}

async function dataUrlToBlob(url: string): Promise<Blob> {
  return (await fetch(url)).blob()
}

export async function buildBackup(): Promise<Blob> {
  const { recipes, list } = getData()
  const file: BackupFile = {
    app: APP,
    version: VERSION,
    exportedAt: new Date().toISOString(),
    settings: getSettings(),
    recipes: await Promise.all(
      recipes.map(async (r) => ({ ...r, photo: r.photo ? await blobToDataUrl(r.photo) : null })),
    ),
    list,
  }
  return new Blob([JSON.stringify(file)], { type: 'application/json' })
}

export function backupFileName(): string {
  return `3bplaner-respaldo-${new Date().toISOString().slice(0, 10)}.json`
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null

function isIngredient(v: unknown): v is Ingredient {
  if (!isObj(v) || typeof v.name !== 'string' || typeof v.qty !== 'number' || !(v.qty > 0)) return false
  if (v.kind === 'product') return typeof v.productId === 'number'
  return v.kind === 'generic' && typeof v.emoji === 'string' && typeof v.unit === 'string'
}

function isStoredRecipe(v: unknown): v is StoredRecipe {
  return (
    isObj(v) &&
    typeof v.id === 'string' &&
    typeof v.name === 'string' &&
    typeof v.createdAt === 'number' &&
    (v.steps === undefined || typeof v.steps === 'string') &&
    (v.fromCommunity === undefined || typeof v.fromCommunity === 'boolean') &&
    (v.photo === null || (typeof v.photo === 'string' && v.photo.startsWith('data:image/'))) &&
    Array.isArray(v.ingredients) &&
    v.ingredients.every(isIngredient)
  )
}

function isListItem(v: unknown): v is ListItem {
  return (
    isObj(v) &&
    typeof v.key === 'string' &&
    typeof v.name === 'string' &&
    (v.kind === 'product' || v.kind === 'generic') &&
    typeof v.unit === 'string' &&
    typeof v.checked === 'boolean' &&
    isObj(v.sources) &&
    Object.values(v.sources).every((q) => typeof q === 'number')
  )
}

export type ImportResult = { ok: true; recipes: number; items: number } | { ok: false; reason: string }

/** Replaces the data on this device with the contents of a backup file. Validates before touching anything. */
export async function restoreBackup(file: File): Promise<ImportResult> {
  let data: unknown
  try {
    data = JSON.parse(await file.text())
  } catch {
    return { ok: false, reason: 'El archivo no es un respaldo válido.' }
  }
  if (!isObj(data) || data.app !== APP) return { ok: false, reason: 'Este archivo no es un respaldo de 3bPlaner.' }
  if (data.version !== VERSION) return { ok: false, reason: 'El respaldo es de otra versión de la app.' }
  if (!Array.isArray(data.recipes) || !Array.isArray(data.list)) {
    return { ok: false, reason: 'El respaldo está incompleto.' }
  }
  if (!data.recipes.every(isStoredRecipe) || !data.list.every(isListItem)) {
    return { ok: false, reason: 'El respaldo tiene datos dañados. No se cambió nada.' }
  }

  const recipes: Recipe[] = await Promise.all(
    (data.recipes as StoredRecipe[]).map(async (r) => ({
      ...r,
      photo: r.photo ? await dataUrlToBlob(r.photo) : null,
    })),
  )
  replaceAllData(recipes, data.list as ListItem[])
  updateSettings(sanitize(data.settings))
  return { ok: true, recipes: recipes.length, items: data.list.length }
}
