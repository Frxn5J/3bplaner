// Service worker: lets the app open and browse without a connection.
//
// - App shell (HTML): network first, so a new version is picked up as soon as there is a signal.
// - /assets/* (hashed file names, never change): cache first.
// - GET /api/*: network first, falling back to the last answer, so products and community
//   recipes can still be browsed offline. Writes (POST/DELETE) are never touched. Challenges
//   (/api/altcha/*) and the review page (/api/admin*) are never cached or answered by this file.
// - Fonts and product pictures from other sites: serve from cache, refresh in the background.
//
// Bump VERSION when this file's behavior changes.
const VERSION = 'v2'
const SHELL = `shell-${VERSION}`
const ASSETS = `assets-${VERSION}`
const API = `api-${VERSION}`
const REMOTE = `remote-${VERSION}`
const KEEP = [SHELL, ASSETS, API, REMOTE]
const MAX_REMOTE_ENTRIES = 400

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(SHELL)
      .then((cache) => cache.addAll(['/', '/icon.svg', '/manifest.webmanifest']))
      .then(() => self.skipWaiting()),
  )
})

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((names) => Promise.all(names.filter((n) => !KEEP.includes(n)).map((n) => caches.delete(n))))
      .then(() => self.clients.claim()),
  )
})

async function networkFirst(request, cacheName, fallbackUrl) {
  const cache = await caches.open(cacheName)
  try {
    const response = await fetch(request)
    if (response.ok) cache.put(fallbackUrl ?? request, response.clone())
    return response
  } catch (error) {
    const cached = await cache.match(fallbackUrl ?? request)
    if (cached) return cached
    throw error
  }
}

async function cacheFirst(request, cacheName) {
  const cache = await caches.open(cacheName)
  const cached = await cache.match(request)
  if (cached) return cached
  const response = await fetch(request)
  if (response.ok) cache.put(request, response.clone())
  return response
}

async function trim(cacheName, max) {
  const cache = await caches.open(cacheName)
  const keys = await cache.keys()
  await Promise.all(keys.slice(0, Math.max(0, keys.length - max)).map((k) => cache.delete(k)))
}

async function staleWhileRevalidate(request, cacheName) {
  const cache = await caches.open(cacheName)
  const cached = await cache.match(request)
  const refresh = fetch(request)
    .then((response) => {
      // Cross-origin images and fonts arrive as opaque responses (status 0); they are still usable.
      if (response.ok || response.type === 'opaque') {
        cache.put(request, response.clone()).then(() => trim(cacheName, MAX_REMOTE_ENTRIES))
      }
      return response
    })
    .catch(() => cached)
  return cached ?? refresh
}

self.addEventListener('fetch', (event) => {
  const { request } = event
  if (request.method !== 'GET') return
  const url = new URL(request.url)

  if (url.origin === self.location.origin) {
    // Left alone, before anything else: challenges are single-use, and the review page and what it
    // loads are private. Even opening /api/admin is a "navigate", which would replace the app shell.
    if (url.pathname.startsWith('/api/altcha/') || url.pathname.startsWith('/api/admin')) return
    if (request.mode === 'navigate') {
      event.respondWith(networkFirst(request, SHELL, '/'))
    } else if (url.pathname.startsWith('/assets/')) {
      event.respondWith(cacheFirst(request, ASSETS))
    } else if (url.pathname.startsWith('/api/')) {
      event.respondWith(networkFirst(request, API))
    } else if (/\.(png|svg|webmanifest|ico)$/.test(url.pathname)) {
      event.respondWith(staleWhileRevalidate(request, SHELL))
    }
    return
  }

  const remoteHosts = ['fonts.googleapis.com', 'fonts.gstatic.com', 'tiendas3b.com']
  if (remoteHosts.includes(url.hostname)) {
    event.respondWith(staleWhileRevalidate(request, REMOTE))
  }
})
