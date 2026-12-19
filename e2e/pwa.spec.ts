import { expect, test } from '@playwright/test'
import { seedViaSyncs } from './seed'

test.beforeAll(seedViaSyncs)

test('serves an installable app and browses saved catalog and detail pages offline', async ({ page, context, request }) => {
  await page.goto('/')
  await expect(page.locator('link[rel="manifest"]')).toHaveAttribute('href', '/manifest.webmanifest')
  const manifestResponse = await request.get('/manifest.webmanifest')
  expect(manifestResponse.headers()['content-type']).toContain('application/manifest+json')
  expect(await manifestResponse.json()).toMatchObject({
    id: '/',
    start_url: '/',
    scope: '/',
    display: 'standalone',
    icons: expect.arrayContaining([
      expect.objectContaining({ sizes: '192x192' }),
      expect.objectContaining({ src: '/icon-512.png', sizes: '512x512' }),
      expect.objectContaining({ sizes: '512x512', purpose: 'maskable' }),
    ]),
  })

  await page.waitForFunction(() => navigator.serviceWorker.controller !== null)
  const saved = (path: string) => page.evaluate(async (url) => Boolean(await caches.match(url)), path)
  await expect.poll(() => saved('/api/v1/content')).toBe(true)

  await page.getByRole('link', { name: 'Mock Movie' }).click()
  await expect(page.getByRole('heading', { name: 'Mock Movie' })).toBeVisible()
  await expect.poll(() => saved('/api/v1/movies/550')).toBe(true)
  expect(await saved('/api/v1/sync')).toBe(false)

  // Simulate an offline movie response cached before playback supported multiple sources.
  await page.evaluate(async () => {
    const cache = await caches.open('unpopularr-library-v1')
    const path = '/api/v1/movies/550'
    const movie = await (await cache.match(path))!.json()
    for (const user of movie.userPlayback) delete user.sourceId
    await cache.put(path, Response.json(movie))
  })
  await context.setOffline(true)
  await page.reload()
  await expect(page.getByText('You’re offline.', { exact: false })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Mock Movie' })).toBeVisible()
  await expect(page.getByRole('cell', { name: 'Alice (Tautulli)' })).toBeVisible()
  await page.getByRole('link', { name: /Back to catalog/ }).click()
  await expect(page.getByRole('link', { name: 'Mock Movie' })).toBeVisible()

  await page.goto('/movies/999999')
  await expect(page.getByText('This data is unavailable offline.')).toBeVisible()
  await page.goto('/activity')
  await expect(page.getByText('Connect to view live activity and run syncs.')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Run sync now' })).toHaveCount(0)

  await context.setOffline(false)
  await expect(page.getByRole('button', { name: 'Run sync now' })).toBeVisible()
  await expect(page.getByText('You’re offline.', { exact: false })).toHaveCount(0)
})
