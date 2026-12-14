import { expect, test } from '@playwright/test'

test('shows the running server version at the bottom of Activity', async ({ page, request }) => {
  const response = await request.get('/api/v1/version')
  expect(response.ok()).toBe(true)
  const { version } = await response.json()
  expect(version).toMatch(/^\d+\.\d+\.\d+/)

  await page.goto('/activity')
  await expect(page.getByRole('main').locator('footer')).toHaveText(`unpopularr v${version}`)
})
