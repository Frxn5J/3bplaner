// Looks for the number whose hash with the salt is the challenge. Runs off the main thread so the
// page stays responsive while it works.
import { sha256 } from './sha256'

type Job = { challenge: string; salt: string; max: number }

const fromHex = (hex: string) => Uint8Array.from(hex.match(/../g) ?? [], (b) => parseInt(b, 16))

self.onmessage = (event: MessageEvent<Job>) => {
  const { challenge, salt, max } = event.data
  const target = fromHex(challenge)
  const encoder = new TextEncoder()

  for (let n = 0; n <= max; n++) {
    const digest = sha256(encoder.encode(salt + n))
    let same = true
    for (let i = 0; i < 32; i++) {
      if (digest[i] !== target[i]) {
        same = false
        break
      }
    }
    if (same) {
      self.postMessage({ number: n })
      return
    }
  }
  self.postMessage({ number: null })
}
