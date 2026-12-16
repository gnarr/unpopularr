/// <reference lib="webworker" />

import { clientsClaim } from 'workbox-core'
import { ExpirationPlugin } from 'workbox-expiration'
import { cleanupOutdatedCaches, createHandlerBoundToURL, precacheAndRoute } from 'workbox-precaching'
import { NavigationRoute, registerRoute } from 'workbox-routing'
import { NetworkFirst } from 'workbox-strategies'

declare const self: ServiceWorkerGlobalScope & {
  __WB_MANIFEST: Parameters<typeof precacheAndRoute>[0]
}

const libraryCache = 'unpopularr-library-v1'
const libraryPath = /^\/api\/v1\/(?:content|instances|(?:movies|series|artists)\/[^/]+|refetch(?:\/(?:movie|series|artist)\/[^/]+)?)$/

clientsClaim()
cleanupOutdatedCaches()

self.addEventListener('message', (event) => {
  if (event.data?.type === 'SKIP_WAITING') event.waitUntil(self.skipWaiting())
})

// Serve server responses when online so an authenticating proxy can still handle navigation.
registerRoute(new NavigationRoute(async (options) => {
  const response = await fetch(options.request).catch(() => null)
  if (!response) return createHandlerBoundToURL('/index.html')(options)
  if (response.redirected || response.status === 401 || response.status === 403) {
    await caches.delete(libraryCache)
  }
  return response
}, { allowlist: [/^\/(?:index\.html|settings\/?|activity\/?|(?:movies|series|artists)\/[^/]+\/?)?(?:\?.*)?$/] }))

precacheAndRoute(self.__WB_MANIFEST, { cleanURLs: false, directoryIndex: '' })

registerRoute(
  ({ url, sameOrigin, request }) =>
    sameOrigin && url.search === '' && libraryPath.test(url.pathname) && !request.headers.has('Authorization'),
  new NetworkFirst({
    cacheName: libraryCache,
    fetchOptions: { cache: 'no-store', redirect: 'manual' },
    plugins: [
      new ExpirationPlugin({ maxEntries: 150, maxAgeSeconds: 7 * 24 * 60 * 60 }),
      {
        async fetchDidSucceed({ request, response }) {
          const denied = response.status === 401 || response.status === 403
          const login = response.type === 'opaqueredirect' || response.redirected ||
            (response.ok && response.headers.get('content-type')?.startsWith('text/html'))
          if (denied || login) await caches.delete(libraryCache)
          if (login) return Response.json({ error: 'Sign in to access your library.' }, { status: 401 })
          if (response.status === 404 || isNoStore(response)) {
            const cache = await caches.open(libraryCache)
            await cache.delete(request)
          }
          return response
        },
        async cacheWillUpdate({ response }) {
          const json = response.headers.get('content-type')?.startsWith('application/json')
          return !isNoStore(response) && (response.status === 204 || (response.status === 200 && json))
            ? response
            : null
        },
        async handlerDidError() {
          return Response.json({ error: 'This data is unavailable offline.' }, { status: 503 })
        },
      },
    ],
  }),
)

function isNoStore(response: Response) {
  return /(?:^|,)\s*no-store\s*(?:,|$)/i.test(response.headers.get('cache-control') ?? '')
}
