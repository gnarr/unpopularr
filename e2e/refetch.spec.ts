import { expect, test } from '@playwright/test'
import { seedViaSyncs } from './seed'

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
