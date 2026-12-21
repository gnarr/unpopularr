import { expect, test } from '@playwright/test'
import { seedViaSyncs } from './seed'

test.beforeAll(seedViaSyncs)

test('movie deletion is opt-in, cancellable and updates the catalog without a sync', async ({ page, request }) => {
  await page.goto('/movies/550')
  const remove = page.getByRole('button', { name: 'Delete Mock Movie from Radarr UHD' })
  await expect(page.getByRole('heading', { name: /Mock Movie/ })).toBeVisible()
  await expect(remove).toHaveCount(0)

  await page.goto('/settings')
  await page.getByLabel('Settings token').fill('test-admin')
  await page.getByRole('button', { name: 'Unlock settings' }).click()
  const toggle = page.getByRole('group', { name: /^Radarr/ }).getByLabel('Allow content deletion')
  await expect(toggle).not.toBeChecked()
  await toggle.check()
  await page.getByText('Save settings', { exact: true }).click()
  await expect(page.getByText(/Settings saved/)).toBeVisible()
  try {
    await page.goto('/')
    await page.getByRole('link', { name: 'Mock Movie' }).click()
    await remove.click()
    const dialog = page.getByRole('dialog', { name: 'Confirm movie deletion' })
    await expect(dialog).toContainText('Delete Mock Movie from Radarr UHD?')
    await expect(dialog).toContainText('movie files and movie folder')
    await expect(dialog).toContainText('1 file (2.4 KiB)')
    const checkbox = dialog.getByRole('checkbox', { name: 'I understand that Unpopularr cannot undo this.' })
    const confirm = dialog.getByRole('button', { name: 'Delete movie' })
    await expect(confirm).toBeDisabled()
    await checkbox.check()
    await expect(confirm).toBeEnabled()
    await dialog.getByRole('button', { name: 'Cancel' }).click()
    await expect(remove).toBeFocused()
    await remove.click()
    await expect(checkbox).not.toBeChecked()
    await expect(confirm).toBeDisabled()
    await checkbox.check()
    await confirm.click()
    await expect(page).toHaveURL('/')
    await expect(page.getByRole('link', { name: 'Mock Show' })).toBeVisible()
    await expect(page.getByRole('link', { name: 'Mock Movie' })).toHaveCount(0)
    expect((await request.get('/api/v1/movies/550')).status()).toBe(404)
  } finally {
    const headers = { 'x-unpopularr-token': 'test-admin' }
    const settings = await (await request.get('/api/v1/settings', { headers })).json()
    settings.config.instances.find((item: { id: string }) => item.id === 'radarr-uhd').allow_content_deletion = false
    await request.put('/api/v1/settings', { headers, data: settings })
    await seedViaSyncs()
  }
})
