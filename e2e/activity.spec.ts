import { expect, test } from '@playwright/test'

test('only Activity is selected on a mixed-case route', async ({ page }) => {
  await page.goto('/Activity')
  await expect(page.getByRole('link', { name: 'Activity' })).toHaveAttribute('aria-current', 'page')
  await expect(page.getByRole('link', { name: 'Catalog', exact: true })).not.toHaveClass(/selected/)
})

test('shows the running server version at the bottom of Activity', async ({ page, request }) => {
  const response = await request.get('/api/v1/version')
  expect(response.ok()).toBe(true)
  const { version } = await response.json()
  expect(version).toMatch(/^\d+\.\d+\.\d+/)

  await page.goto('/activity')
  await expect(page.getByRole('main').locator('footer')).toHaveText(`unpopularr v${version}`)
})
