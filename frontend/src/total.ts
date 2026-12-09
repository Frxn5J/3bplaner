import { request } from './communityApi'
import type { ListItem } from './types'

export type ProductPrice = {
  id: number
  price_cents: number | null
  price_min_cents: number | null
  price_max_cents: number | null
}

export type Estimate = {
  /** Cheapest and most expensive the priced items can add up to, in cents. */
  min: number
  max: number
  priced: number
  /** Items that cannot be added: no price yet, or not a catalog product. */
  unpriced: number
}

const quantity = (item: ListItem) => Object.values(item.sources).reduce((a, b) => a + b, 0)

/**
 * Adds up the list. A product's price is the store's own when it has one, otherwise the range the
 * community agreed on, so the answer is a range too. Items without a price are counted apart
 * instead of being treated as free.
 */
export function estimate(items: ListItem[], prices: Map<number, ProductPrice>): Estimate {
  const total: Estimate = { min: 0, max: 0, priced: 0, unpriced: 0 }
  for (const item of items) {
    const p = item.kind === 'product' && item.productId !== undefined ? prices.get(item.productId) : undefined
    const qty = quantity(item)
    if (p && p.price_cents !== null) {
      total.min += Math.round(qty * p.price_cents)
      total.max += Math.round(qty * p.price_cents)
      total.priced++
    } else if (p && p.price_min_cents !== null && p.price_max_cents !== null) {
      total.min += Math.round(qty * p.price_min_cents)
      total.max += Math.round(qty * p.price_max_cents)
      total.priced++
    } else {
      total.unpriced++
    }
  }
  return total
}

const CHUNK = 200 // the server accepts at most this many ids per request

export async function fetchPrices(ids: number[], signal?: AbortSignal): Promise<ProductPrice[]> {
  const rows: ProductPrice[] = []
  for (let i = 0; i < ids.length; i += CHUNK) {
    const part = ids.slice(i, i + CHUNK).join(',')
    rows.push(...(await request<ProductPrice[]>(`/api/products/prices?ids=${part}`, { signal })))
  }
  return rows
}
