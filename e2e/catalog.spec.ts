import { expect, test } from '@playwright/test'
import { seedViaSyncs } from './seed'

test.use({ serviceWorkers: 'block' })
test.beforeAll(seedViaSyncs)

test('filter, sort and reset a phone-sized catalog', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto('/')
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

test('return to the current catalog page and search across all pages', async ({ page }) => {
  await page.route('**/api/v1/content', async route => {
    const response = await route.fetch()
    const items = await response.json()
    const movie = items.find((item: { contentType: string }) => item.contentType === 'movie')
    const extras = Array.from({ length: 50 }, (_, i) => ({
      ...movie, displayName: 'Extra ' + i + ' with a very long title and subtitle', tmdbId: 1000 + i, sizeOnDiskBytes: 10000,
    }))
    await route.fulfill({ json: [...extras, movie] })
  })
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
