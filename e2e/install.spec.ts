import { expect, test } from '@playwright/test'

test('dismissing the install prompt frees the row and survives reload', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 667 })
  const offerInstall = async () => {
    await expect(page.getByRole('navigation')).toBeVisible()
    await expect.poll(() => page.evaluate(() =>
      window.dispatchEvent(new Event('beforeinstallprompt', { cancelable: true })),
    )).toBe(false)
  }

  await page.goto('/')
  await offerInstall()
  const install = page.getByRole('button', { name: 'Install app' })
  await expect(install).toBeVisible()
  await page.getByRole('button', { name: 'Dismiss install prompt' }).click()
  await expect(install).toBeHidden()
  await expect(page.locator('header + main')).toBeVisible()

  await page.reload()
  await offerInstall()
  await expect(install).toBeHidden()
})
