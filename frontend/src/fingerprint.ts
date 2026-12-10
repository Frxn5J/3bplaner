import { sha256, toHex } from './sha256'

// A fingerprint of this browser: what it says about its screen, graphics and settings, hashed.
// It is not unique (phones of one model look alike) and it is not secret; the server only uses it
// to notice the same browser reporting again from other network addresses. Only the hash leaves
// the device. Values that change while using the phone (window size, orientation) are left out.

function canvasSignal(): string {
  const canvas = document.createElement('canvas')
  canvas.width = 220
  canvas.height = 40
  const ctx = canvas.getContext('2d')
  if (!ctx) return ''
  ctx.textBaseline = 'top'
  ctx.font = '16px Arial, sans-serif'
  ctx.fillStyle = '#f60'
  ctx.fillRect(110, 2, 60, 24)
  ctx.fillStyle = '#069'
  ctx.fillText('3bPlaner, Cwm fjordbank glyphs vext quiz', 2, 8)
  ctx.fillStyle = 'rgba(102, 204, 0, 0.7)'
  ctx.font = '18px serif'
  ctx.fillText('🍅🥦 ñandú', 4, 18)
  return canvas.toDataURL()
}

function graphicsSignal(): string {
  const gl = document.createElement('canvas').getContext('webgl')
  if (!gl) return ''
  const info = gl.getExtension('WEBGL_debug_renderer_info')
  const vendor = gl.getParameter(info ? info.UNMASKED_VENDOR_WEBGL : gl.VENDOR)
  const renderer = gl.getParameter(info ? info.UNMASKED_RENDERER_WEBGL : gl.RENDERER)
  return `${vendor}|${renderer}`
}

function attempt<T>(read: () => T, fallback: T): T {
  try {
    return read()
  } catch {
    return fallback
  }
}

function collect(): string {
  const nav = navigator as Navigator & { deviceMemory?: number }
  return JSON.stringify([
    attempt(canvasSignal, ''),
    attempt(graphicsSignal, ''),
    // Same either way up.
    Math.max(screen.width, screen.height),
    Math.min(screen.width, screen.height),
    screen.colorDepth,
    window.devicePixelRatio,
    attempt(() => Intl.DateTimeFormat().resolvedOptions().timeZone, ''),
    nav.languages?.join(',') ?? nav.language,
    nav.platform,
    nav.hardwareConcurrency,
    nav.deviceMemory ?? null,
    nav.maxTouchPoints,
  ])
}

let cached: string | null = null

/** SHA-256 in hex of this browser's signals; the same on every call. */
export function deviceFingerprint(): string {
  cached ??= toHex(sha256(new TextEncoder().encode(collect())))
  return cached
}
