import { expect, test } from '@playwright/test'
import { seedViaSyncs } from './seed'

test.use({ serviceWorkers: 'block' })
test.beforeAll(seedViaSyncs)

test('shows Refetch evidence, remembers column visibility, and reports scheduler progress', async ({ page }) => {
  const scoredAt = '2026-03-01T04:05:06Z'
  const summary = { score: 67, scoredAt, covered: 1, total: 1, failures: 1 }
  let latestScore = summary.score
  await page.clock.install()
  await page.route('**/api/v1/refetch', (route) =>
    route.fulfill({ json: { items: { 'movie:550': { ...summary, score: latestScore } } } }),
  )
  await page.route('**/api/v1/refetch/movie/550', (route) =>
    route.fulfill({ json: {
      summary,
      queued: 0,
      children: {
        '550': {
          summary,
          samples: [{
            episode: null,
            instanceId: 'radarr-uhd',
            scoredAt,
            score: 67,
            evidence: [{ source: 'usenet', indexer: 'Mock NZBs', seeders: null, contribution: 0.8 }],
          }],
          failure: { message: 'Upstream returned HTTP 429', failedAt: scoredAt, retryAt: scoredAt },
        },
      },
    } }),
  )
  await page.route('**/api/v1/refetch/activity', (route) =>
    route.fulfill({ json: {
      currentTarget: 'series:123:1',
      completedSearches: 2,
      rated: 1,
      unrated: 2,
      failures: 1,
      oldestScoreAt: scoredAt,
      nextSearchAt: scoredAt,
    } }),
  )

  await page.goto('/')
  await expect(page.getByRole('columnheader', { name: 'Refetch' })).toBeVisible()
  const refetchCell = page.getByRole('row', { name: /Mock Movie/ }).getByRole('cell').last()
  await expect(refetchCell).toHaveText('67')
  latestScore = 12
  await page.clock.fastForward(30_000)
  await expect(refetchCell).toHaveText('12')
  await page.getByRole('checkbox', { name: 'Show Refetch' }).uncheck()
  await page.reload()
  await expect(page.getByRole('checkbox', { name: 'Show Refetch' })).not.toBeChecked()
  await expect(page.getByRole('columnheader', { name: 'Refetch' })).toHaveCount(0)
  await page.getByRole('link', { name: 'Mock Movie' }).click()
  await page.locator('summary').filter({ hasText: 'Refetch 67' }).click()
  await expect(page.getByText('Mock NZBs · Usenet · 0.80 evidence')).toBeVisible()
  await expect(page.getByText(/Upstream returned HTTP 429/)).toBeVisible()
  await page.goto('/activity')
  await expect(page.getByRole('heading', { name: 'Refetch scheduler' })).toBeVisible()
  await expect(page.getByText('1 rated · 2 unrated · 1 failed')).toBeVisible()
})

test('refreshes Reclaim on the first unknown Refetch score and skips unchanged polls', async ({ page }) => {
  await page.clock.install()
  let reads = 0
  await page.route('**/api/v1/movies/550', async (route) => {
    reads += 1
    const response = await route.fetch()
    const movie = await response.json()
    await route.fulfill({ json: { ...movie, reclaimScore: reads === 1 ? 17 : 64 } })
  })
  let queued = 0
  await page.route('**/api/v1/refetch/movie/550', (route) =>
    route.fulfill({ json: {
      summary: { score: null, scoredAt: null, covered: 0, total: 1, failures: 0 },
      queued, children: {},
    } }),
  )

  await page.goto('/movies/550')
  await expect(page.getByText('64 / 100', { exact: true })).toBeVisible()
  queued = 1
  await page.clock.fastForward(30_000)
  await expect(page.getByRole('button', { name: 'Refetch score queued' })).toBeDisabled()
  expect(reads).toBe(2)
})

test('queues a Refetch calculation from a detail page and updates the button when it finishes', async ({ page }) => {
  let queued = 0
  let score: number | null = null
  let requests = 0
  await page.clock.install()
  await page.route('**/api/v1/refetch/movie/550', (route) => {
    if (route.request().method() === 'POST') {
      requests += 1
      queued = 1
      return route.fulfill({ status: 202, json: { queued } })
    }
    const summary = {
      score, scoredAt: score === null ? null : '2026-03-01T04:05:06Z',
      covered: score === null ? 0 : 1, total: 1, failures: 0,
    }
    return route.fulfill({ json: {
      summary, queued, children: { '550': { summary, samples: [], failure: null } },
    } })
  })

  await page.goto('/movies/550')
  await page.getByRole('button', { name: 'Calculate Refetch score', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Refetch score queued' })).toBeDisabled()
  expect(requests).toBe(1)

  queued = 0
  score = 0
  await page.clock.fastForward(5_000)
  await expect(page.getByRole('button', { name: 'Recalculate Refetch score', exact: true })).toBeEnabled()
  await expect(page.locator('summary').filter({ hasText: 'Refetch 0' })).toBeVisible()
})
