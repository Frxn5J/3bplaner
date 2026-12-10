export type Ingredient =
  | { kind: 'product'; productId: number; name: string; image: string | null; qty: number }
  | { kind: 'generic'; name: string; emoji: string; qty: number; unit: string }

export type Recipe = {
  id: string
  name: string
  /** Photo stored on the device (already shrunk). */
  photo: Blob | null
  ingredients: Ingredient[]
  /** How it is made. Optional, several lines; recipes saved before it existed do not have it. */
  steps?: string
  createdAt: number
  /** True once the recipe was sent to the shopping list: it shows under "De la semana". */
  weekly?: boolean
  /** Saved from the community: it can be used and edited here, but not shared again. */
  fromCommunity?: boolean
}

export type ListItem = {
  /** Same key = same thing to buy, so quantities merge. */
  key: string
  kind: 'product' | 'generic'
  name: string
  emoji?: string
  image?: string | null
  productId?: number
  unit: string
  checked: boolean
  /** When it was marked as bought; drives the optional automatic cleanup. */
  checkedAt?: number
  /** Quantity contributed by each recipe id, plus 'manual' for hand-added ones. */
  sources: Record<string, number>
}

export const MAX_STEPS = 3000

export const MANUAL = 'manual'
export const UNITS = ['pza', 'kg', 'g', 'L', 'ml', 'manojo', 'cdta', 'cda', 'taza']

export const qtyStep = (unit: string) => (unit === 'pza' ? 1 : 0.5)

export function formatQty(n: number): string {
  return Number.isInteger(n) ? String(n) : n.toFixed(2).replace(/0$/, '')
}

export const newId = () => Date.now().toString(36) + Math.random().toString(36).slice(2, 8)
