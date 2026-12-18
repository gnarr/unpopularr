import { expect, test } from '@playwright/test'
import { seedViaSyncs } from './seed'

test.beforeAll(seedViaSyncs)

test('catalog links through to the series details page', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('link', { name: 'Mock Show' }).click()
  await expect(page).toHaveURL(/\/series\/7777$/)
  await expect(page.getByRole('heading', { name: /Mock Show/ })).toBeVisible()
})

test('season cards render the episode matrix with watch states', async ({ page }) => {
  await page.goto('/series/7777')
  await expect(page.getByRole('heading', { name: /Mock Show/ })).toBeVisible()

  // Legend appears once above the season cards.
  await expect(page.getByText('Watched (bright = recent)')).toBeVisible()

  // Season 1: 2 of 3 released episodes on disk, sizes summed from episode files.
  const season1 = page.getByTestId('season-1')
  await expect(season1.getByRole('heading', { name: 'Season 1' })).toBeVisible()
  await expect(season1.getByText('2/3 episodes · 2.1 KiB')).toBeVisible()
  await expect(season1.getByText('2 plays')).toBeVisible()

  // Watched episode: indigo cell with play stats in the tooltip.
  const pilot = season1.getByTitle(/^S01E01/)
  await expect(pilot).toHaveAttribute('title', /Pilot · 1000 B · 1 play · watched/)
  await expect(pilot).toHaveClass(/bg-indigo-500/)

  // On disk but never watched: the deletion-candidate red tint.
  const growth = season1.getByTitle(/^S01E02/)
  await expect(growth).toHaveAttribute('title', /Growth · 1.2 KiB · never watched/)
  await expect(growth).toHaveClass(/bg-red-500\/15/)

  // Watched then deleted: missing cell that still reports its plays.
  const deleted = season1.getByTitle(/^S01E03/)
  await expect(deleted).toHaveAttribute('title', /Deleted One · missing · 1 play/)

  // Season 2: on-disk episode never watched -> chip; unaired finale is dashed.
  const season2 = page.getByTestId('season-2')
  await expect(season2.getByText('Never watched')).toBeVisible()
  const finale = season2.getByTitle(/^S02E02/)
  await expect(finale).toHaveAttribute('title', /Unaired Finale · unaired/)
  await expect(finale).toHaveClass(/border-dashed/)

  // Specials are excluded from the matrix entirely.
  await expect(page.getByTestId('season-0')).toHaveCount(0)

  // The legacy play without episode positions surfaces in the footnote.
  await expect(page.getByText("1 play isn't shown per episode")).toBeVisible()

  await page.screenshot({ path: 'test-results/series-details.png', fullPage: true })
})

test('renders the watch-time-by-episode strip', async ({ page }) => {
  await page.goto('/series/7777')
  await expect(page.getByRole('heading', { name: 'Watch time by episode' })).toBeVisible()

  const strip = page.getByTestId('episode-playback-strip')
  await expect(strip).toBeVisible()
  // One bar per released episode (unaired S02E02 is excluded).
  expect(await strip.getByTestId('episode-bar').count()).toBeGreaterThan(0)

  // The watched pilot's bar reuses the episode tooltip and the indigo fill.
  const pilot = strip.getByTitle(/^S01E01/)
  await expect(pilot).toHaveAttribute('title', /Pilot .* 1 play · watched/)
  await expect(pilot.locator('div')).toHaveClass(/bg-indigo-500/)

  // On disk but never watched: baseline tick in the deletion red.
  const growth = strip.getByTitle(/^S01E02/)
  await expect(growth.locator('div')).toHaveClass(/bg-red-500/)
})

test.describe('season cleanup', () => {
  test.use({ serviceWorkers: 'block' })

  test('season deletion requires a fresh confirmation and targets one instance', async ({ page }) => {
    await page.route('**/api/v1/instances', async route => {
      const response = await route.fetch()
      const json = await response.json()
      json.find((item: { id: string }) => item.id === 'sonarr-hd').allowSeasonDeletion = true
      await route.fulfill({ response, json })
    })
    const preview = { instance: 'sonarr-hd', tvdbId: 7777, seriesId: 9, season: 2, fileIds: [15], sizeBytes: 800 }
    let deletions = 0
    let syncs = 0
    page.on('request', request => {
      if (request.method() === 'POST' && request.url().endsWith('/api/v1/sync')) syncs++
    })
    await page.route('**/api/v1/series/7777', async route => {
      const response = await route.fetch()
      const json = await response.json()
      if (deletions) {
        const season = json.seasons[1]
        season.episodesWithFiles = 0
        season.sizeOnDiskBytes = 0
        season.episodes[0].hasFile = false
        json.instanceDetails[0].seasonNumbers = [1]
      }
      await route.fulfill({ response, json })
    })
    await page.route('**/api/v1/series/7777/seasons/2?instance=sonarr-hd', async route => {
      if (route.request().method() === 'GET') return route.fulfill({ json: preview })
      expect(route.request().method()).toBe('DELETE')
      expect(route.request().postDataJSON()).toEqual({ confirmed: true, preview })
      deletions++
      await route.fulfill({ status: 204 })
    })
    await page.goto('/series/7777')
    const open = page.getByTestId('season-2').getByRole('button', { name: 'Unmonitor & delete' })
    await open.click()
    const dialog = page.getByRole('dialog')
    await expect(dialog).toContainText('Sonarr HD')
    await expect(dialog).toContainText('1 file (800 B)')
    const confirm = dialog.getByRole('button', { name: 'Unmonitor & delete' })
    await expect(confirm).toBeDisabled()
    await dialog.getByRole('checkbox').check()
    await expect(confirm).toBeEnabled()
    await dialog.getByText('Cancel').click()
    await expect(open).toBeFocused()
    await page.keyboard.press('Enter')
    await expect(dialog).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(open).toBeFocused()
    expect(deletions).toBe(0)
    await open.click()
    await expect(dialog.getByRole('checkbox')).not.toBeChecked()
    await expect(confirm).toBeDisabled()
    await dialog.getByRole('checkbox').check()
    await confirm.click()
    const season = page.getByTestId('season-2')
    await expect(season.getByTitle(/^S02E01/)).toHaveAttribute('title', /missing/)
    await expect(open).toHaveCount(0)
    expect(syncs).toBe(0)
    expect(deletions).toBe(1)
  })
})
