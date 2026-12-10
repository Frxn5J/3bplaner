type Challenge = { algorithm: string; challenge: string; salt: string; signature: string; maxnumber: number }

async function fetchChallenge(signal?: AbortSignal): Promise<Challenge> {
  let res: Response
  try {
    res = await fetch('/api/altcha/challenge', { signal })
  } catch (e) {
    if (e instanceof DOMException && e.name === 'AbortError') throw e
    throw new Error('No hay conexión con el servidor.')
  }
  if (!res.ok) {
    const body = await res.json().catch(() => null)
    throw new Error(body?.error ?? `Error ${res.status}`)
  }
  return res.json()
}

function findNumber(c: Challenge, signal?: AbortSignal): Promise<number> {
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL('./pow.worker.ts', import.meta.url), { type: 'module' })
    signal?.addEventListener(
      'abort',
      () => {
        worker.terminate()
        reject(new DOMException('Aborted', 'AbortError'))
      },
      { once: true },
    )
    worker.onmessage = (e: MessageEvent<{ number: number | null }>) => {
      worker.terminate()
      if (e.data.number === null) reject(new Error('No solution found'))
      else resolve(e.data.number)
    }
    worker.onerror = () => {
      worker.terminate()
      reject(new Error('The check could not run'))
    }
    worker.postMessage({ challenge: c.challenge, salt: c.salt, max: c.maxnumber })
  })
}

/**
 * Asks the server for a challenge and does the work it asks for (about a second of CPU).
 * Returns what to send with the request. Each one works once and for a few minutes.
 */
export async function solveChallenge(signal?: AbortSignal): Promise<string> {
  const c = await fetchChallenge(signal)
  const number = await findNumber(c, signal)
  return btoa(
    JSON.stringify({ algorithm: c.algorithm, challenge: c.challenge, salt: c.salt, signature: c.signature, number }),
  )
}
