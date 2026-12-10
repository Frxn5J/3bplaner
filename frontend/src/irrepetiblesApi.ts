import { solveChallenge } from './altcha'
import { blobToBase64, type ReportReason, request } from './communityApi'
import { deviceFingerprint } from './fingerprint'
import { shrinkImage } from './image'

/** Prices that several different people agree on. */
export type PriceRange = { min_cents: number; max_cents: number; people: number }

export type Irrepetible = {
  id: number
  description: string
  /** The price as it was posted: what to show while there is no range. */
  price_cents: number
  created_at: string
  mine: boolean
  /** Different people, besides the poster, who said they saw it too. */
  seen: number
  /** What this device answered when it said it saw it, if it did. */
  my_cents: number | null
  range: PriceRange | null
}

export type IrrepetiblePage = { items: Irrepetible[]; total: number; page: number; per_page: number }

export const irrepetiblePhoto = (id: number) => `/api/irrepetibles/${id}/photo`

export const listIrrepetibles = (page: number, signal?: AbortSignal) =>
  request<IrrepetiblePage>(`/api/irrepetibles?page=${page}&per_page=20`, { signal })

export const getIrrepetible = (id: number, signal?: AbortSignal) =>
  request<Irrepetible>(`/api/irrepetibles/${id}`, { signal })

const json = { 'Content-Type': 'application/json' }

/** Photo, description and price are all required. Returns the id of the new offer. */
export async function publishIrrepetible(photo: Blob, description: string, pesos: number): Promise<number> {
  // The proof of work is done while the photo is shrunk.
  const [small, proof] = await Promise.all([shrinkImage(photo, 800, 0.72), solveChallenge()])
  const { id } = await request<{ id: number }>('/api/irrepetibles', {
    method: 'POST',
    headers: json,
    body: JSON.stringify({
      description,
      price: pesos,
      photo: await blobToBase64(small),
      altcha: proof,
      fingerprint: deviceFingerprint(),
    }),
  })
  return id
}

/** "I saw it too". `pesos` null means at the same price as posted. Returns the offer as it is now. */
export async function sawIrrepetible(id: number, pesos: number | null): Promise<Irrepetible> {
  const proof = await solveChallenge()
  return request<Irrepetible>(`/api/irrepetibles/${id}/seen`, {
    method: 'POST',
    headers: json,
    body: JSON.stringify({ price: pesos, altcha: proof, fingerprint: deviceFingerprint() }),
  })
}

/** Takes back "I saw it too". */
export const unsawIrrepetible = (id: number) =>
  request<Irrepetible>(`/api/irrepetibles/${id}/seen`, { method: 'DELETE' })

export const deleteIrrepetible = (id: number) => request<void>(`/api/irrepetibles/${id}`, { method: 'DELETE' })

export async function reportIrrepetible(id: number, reason: ReportReason): Promise<void> {
  const proof = await solveChallenge()
  await request<void>(`/api/irrepetibles/${id}/report`, {
    method: 'POST',
    headers: json,
    body: JSON.stringify({ reason, altcha: proof, fingerprint: deviceFingerprint() }),
  })
}
