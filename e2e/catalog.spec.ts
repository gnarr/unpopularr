import { expect, test, type Page } from '@playwright/test'
import { seedViaSyncs } from './seed'

test.use({ serviceWorkers: 'block' })
test.beforeAll(seedViaSyncs)

test('filter, sort and reset a phone-sized catalog', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto('/')
  await expect(page.getByText('Total storage')).toContainText('8 TiB')
  await expect(page.getByText('Available', { exact: false }).filter({ hasText: '2 TiB' })).toContainText('25%')
  await expect(page.getByText(/Estimates assume/)).toBeVisible()
  await expect(page.getByText('Some media drives', { exact: false })).toHaveCount(0)
  await page.getByRole('button', { name: 'Movies' }).click()
  await expect(page.getByText('1 result', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Series' }).click()
  await expect(page.getByText('2 results')).toBeVisible()
  await page.locator('summary').click()
  await expect(page.getByRole('checkbox', { name: 'Sonarr HD' })).toBeInViewport()
  await page.getByText('Radarr UHD', { exact: true }).filter({ has: page.getByRole('checkbox') }).click()
  await page.keyboard.press('Escape')
  await expect(page.getByText('1 result', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Reset' }).click()
  await page.getByLabel('Sort by').selectOption('displayName')
  await expect(page.locator('tbody tr').first()).toContainText('Mock Artist')
  await page.getByRole('button', { name: 'Sort descending' }).click()
  await expect(page.locator('tbody tr').first()).toContainText('Mock Show')
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(375)
})

test('refreshes storage separately and recovers from unavailable drives', async ({ page }) => {
  let available = false
  await page.route('**/api/v1/storage', route => route.fulfill({ json: {
    capacity: { totalBytes: available ? 1024 : 0, availableBytes: 0, partial: !available, estimated: false },
    refreshAfterMs: 250,
  } }))
  await page.goto('/')
  await expect(page.getByText('Storage unavailable')).toBeVisible()
  available = true
  await expect(page.getByText('Total storage')).toContainText('1 KiB')
  await expect(page.getByText(/Estimates assume/)).toHaveCount(0)
  await expect(page.getByText(/Available.*0 B/)).toContainText('0%')
})

async function mockLargeCatalog(page: Page, extraCount: number) {
  await page.route('**/api/v1/content', async route => {
    const response = await route.fetch()
    const items = await response.json()
    const movie = items.find((item: { contentType: string }) => item.contentType === 'movie')
    const extras = Array.from({ length: extraCount }, (_, i) => ({
      ...movie, displayName: 'Extra ' + i + ' with a very long title and subtitle', tmdbId: 1000 + i, sizeOnDiskBytes: 10000,
    }))
    await route.fulfill({ json: [...extras, movie] })
  })
}

test('restore deep catalog scroll on cached and expired returns', async ({ page }) => {
  await page.clock.install()
  await mockLargeCatalog(page, 40)
  let catalogRequests = 0
  page.on('request', request => {
    if (request.url().endsWith('/api/v1/content')) catalogRequests++
  })
  await page.goto('/')
  const movie = page.getByRole('link', { name: 'Mock Movie' })
  await movie.scrollIntoViewIfNeeded()
  const offset = await page.evaluate(() => window.scrollY)
  expect(offset).toBeGreaterThan(1500)

  for (const expire of [false, true]) {
    await movie.click()
    const back = page.getByRole('link', { name: /Back to catalog/ })
    await expect(back).toBeInViewport()
    await expect(page.getByRole('link', { name: 'Catalog', exact: true })).toHaveClass(/selected/)
    if (expire) await page.clock.fastForward('06:00')
    await back.click()
    await expect(movie).toBeInViewport()
    expect(catalogRequests).toBe(expire ? 2 : 1)
    await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(offset)
  }
})

test('return to the current catalog page and search across all pages', async ({ page }) => {
  await mockLargeCatalog(page, 50)
  await page.goto('/')
  for (const width of [320, 768, 1050, 1280]) {
    await page.setViewportSize({ width, height: 800 })
    await expect(page.getByRole('button', { name: 'Next' })).toBeVisible()
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width)
  }
  await page.getByRole('button', { name: 'Next' }).click()
  await page.getByRole('link', { name: 'Mock Movie' }).click()
  await page.getByRole('link', { name: /Back to catalog/ }).click()
  await expect(page.getByText('51–51 of 51')).toBeVisible()
  await page.getByRole('searchbox').fill('Extra')
  await expect(page.getByText('50 results')).toBeVisible()
  await page.getByRole('searchbox').clear()
  await expect(page.getByText('1–50 of 51')).toBeVisible()
})
