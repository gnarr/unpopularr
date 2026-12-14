import { useEffect, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useRegisterSW } from 'virtual:pwa-register/react'
import { useOnline } from '../lib/useOnline'
import { Button } from './Button'

interface InstallPromptEvent extends Event {
  prompt(): Promise<unknown>
}

export function PwaControls() {
  const online = useOnline()
  const queryClient = useQueryClient()
  const [installPrompt, setInstallPrompt] = useState<InstallPromptEvent | null>(null)
  const { needRefresh: [updateAvailable, setUpdateAvailable], updateServiceWorker } = useRegisterSW()

  useEffect(() => {
    const capturePrompt = (event: Event) => {
      event.preventDefault()
      setInstallPrompt(event as InstallPromptEvent)
    }
    const clearPrompt = () => setInstallPrompt(null)
    window.addEventListener('beforeinstallprompt', capturePrompt)
    window.addEventListener('appinstalled', clearPrompt)
    return () => {
      window.removeEventListener('beforeinstallprompt', capturePrompt)
      window.removeEventListener('appinstalled', clearPrompt)
    }
  }, [])

  useEffect(() => {
    const workers = navigator.serviceWorker
    if (!workers || workers.controller) return
    // The first queries may finish before the service worker can save them.
    const refresh = () => { void queryClient.invalidateQueries() }
    workers.addEventListener('controllerchange', refresh, { once: true })
    return () => workers.removeEventListener('controllerchange', refresh)
  }, [queryClient])

  if (online && !updateAvailable && !installPrompt) return null

  return (
    <div className="border-b border-slate-800 bg-slate-900">
      <div className="mx-auto flex max-w-screen-2xl flex-wrap items-center gap-3 px-4 py-2 text-sm sm:px-6">
        {!online && <p role="status" className="text-amber-200">You’re offline. You can browse saved library data.</p>}
        {updateAvailable && (
          <div className="flex flex-wrap items-center gap-3">
            <p role="status" className="text-slate-300">An update is available.</p>
            <Button onClick={() => void updateServiceWorker()}>Reload app</Button>
            <button type="button" onClick={() => setUpdateAvailable(false)} className="text-slate-400 hover:text-slate-200">
              Later
            </button>
          </div>
        )}
        {online && installPrompt && (
          <Button className="ml-auto" onClick={() => {
            setInstallPrompt(null)
            void installPrompt.prompt().catch(() => {})
          }}>Install app</Button>
        )}
      </div>
    </div>
  )
}
