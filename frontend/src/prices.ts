import { request } from './communityApi'

export const money = new Intl.NumberFormat('es-MX', { style: 'currency', currency: 'MXN' })

export type PriceInfo = {
  price_cents: number | null
  price_min_cents: number | null
  price_max_cents: number | null
}

export const formatCents = (cents: number) => money.format(cents / 100)

/** What to show for a product: the store's own price, else the range people agreed on, else nothing. */
export function priceText(p: PriceInfo): string | null {
  if (p.price_cents !== null) return formatCents(p.price_cents)
  if (p.price_min_cents !== null && p.price_max_cents !== null) {
    return p.price_min_cents === p.price_max_cents
      ? formatCents(p.price_min_cents)
      : `${formatCents(p.price_min_cents)} – ${formatCents(p.price_max_cents)}`
  }
  return null
}

export type ReportResult = {
  range: { min_cents: number; max_cents: number; reports: number } | null
  your_price_cents: number
  needed_for_first_range: number
}

/** `proof` comes from `solveChallenge`; `fingerprint` from `deviceFingerprint`. */
export const reportPrice = (productId: number, pesos: number, proof: string, fingerprint: string) =>
  request<ReportResult>(`/api/products/${productId}/prices`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ price: pesos, altcha: proof, fingerprint }),
  })

/** Accepts "29.90" and "29,90". Returns null when it is not a usable price. */
export function parsePesos(text: string): number | null {
  const n = Number(text.trim().replace(',', '.'))
  return Number.isFinite(n) && n >= 0.01 && n <= 100_000 ? Math.round(n * 100) / 100 : null
}
