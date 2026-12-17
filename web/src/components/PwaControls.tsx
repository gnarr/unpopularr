import { useEffect, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useRegisterSW } from 'virtual:pwa-register/react'
import { Download, X } from 'lucide-react'
import { safeGet, safeSet } from '../lib/storage'
import { useOnline } from '../lib/useOnline'
import { Button } from './Button'

const DISMISSED_KEY = 'unpopularr.install.dismissed'

interface InstallPromptEvent extends Event {
  prompt(): Promise<unknown>
}

export function PwaControls() {
  const online = useOnline()
  const queryClient = useQueryClient()
  const [dismissed, setDismissed] = useState(() => safeGet(DISMISSED_KEY) === 'true')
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

  const showInstall = online && !dismissed && installPrompt !== null
  if (online && !updateAvailable && !showInstall) return null

  return (
    <div className="border-b border-slate-800 bg-slate-900">
      <div className="shell flex flex-wrap items-center gap-3 text-sm">
        {!online && <p role="status" className="py-2 text-amber-200">You’re offline. You can browse saved library data.</p>}
        {updateAvailable && (
          <div className="flex flex-wrap items-center gap-3 py-2">
            <p role="status" className="text-slate-300">An update is available.</p>
            <Button onClick={() => void updateServiceWorker()}>Reload app</Button>
            <button type="button" onClick={() => setUpdateAvailable(false)} className="text-slate-400 hover:text-slate-200">
              Later
            </button>
          </div>
        )}
        {showInstall && (
          <div className="ml-auto flex items-center">
            <button
              type="button"
              className="flex h-8 items-center gap-2 px-2 font-medium text-indigo-300 hover:text-indigo-200"
              onClick={() => {
                setInstallPrompt(null)
                void installPrompt.prompt().catch(() => {})
              }}
            >
              <Download size={15} /> Install app
            </button>
            <button
              type="button"
              aria-label="Dismiss install prompt"
              className="grid size-8 place-items-center text-slate-400 hover:text-slate-200"
              onClick={() => {
                setDismissed(true)
                safeSet(DISMISSED_KEY, 'true')
              }}
            >
              <X size={16} />
            </button>
          </div>
        )}
      </div>
    </div>
  )
}
