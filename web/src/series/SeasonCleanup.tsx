import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Trash2 } from 'lucide-react'
import { request } from '../api/http'
import { useQueryClient } from '@tanstack/react-query'
import { queryKeys } from '../api/queryKeys'
import type { InstanceReference } from '../api/types'
import { formatBytes } from '../lib/format'

interface Props {
  title: string
  tvdbId: number
  season: number
  libraries: InstanceReference[]
}

interface Preview {
  fileIds: number[]
  sizeBytes: number
}

export function SeasonCleanup(props: Props) {
  const [open, setOpen] = useState(false)
  const [result, setResult] = useState('')
  const client = useQueryClient()

  return (
    <>
      <button type="button" className="flex items-center gap-1 text-xs text-red-300 hover:text-red-200"
        onClick={() => setOpen(true)}>
        <Trash2 size={14} /> Unmonitor &amp; delete
      </button>
      {result && <span role="status" className="text-xs text-slate-300">{result}</span>}
      {open && <CleanupDialog {...props} close={() => setOpen(false)} done={(name, refreshed) => {
        setOpen(false)
        if (!refreshed) {
          setResult(`Deleted on ${name}. Series refresh failed. Run a sync to update the catalog.`)
          return
        }
        setResult(`Season unmonitored and files deleted on ${name}.`)
        void client.invalidateQueries({ queryKey: queryKeys.series(props.tvdbId) })
        void client.invalidateQueries({ queryKey: queryKeys.content })
      }} />}
    </>
  )
}

function CleanupDialog({ title, tvdbId, season, libraries, close, done }: Props & {
  close: () => void
  done: (name: string, refreshed: boolean) => void
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [id, setId] = useState(libraries.length === 1 ? libraries[0].id : '')
  const library = libraries.find(item => item.id === id)
  const [preview, setPreview] = useState<Preview | null>(null)
  const [confirmed, setConfirmed] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const path = `/api/v1/series/${tvdbId}/seasons/${season}?instance=${encodeURIComponent(id)}`

  useLayoutEffect(() => {
    const element = dialog.current
    element?.showModal()
    return () => element?.close()
  }, [])
  useEffect(() => {
    if (!id) return
    const controller = new AbortController()
    request<Preview>(path, { cache: 'no-store', signal: controller.signal })
      .then(data => { if (!controller.signal.aborted) setPreview(data) })
      .catch(err => { if (!controller.signal.aborted) setError(err.message) })
    return () => controller.abort()
  }, [id, path])

  async function remove() {
    if (!library || !confirmed || !preview || busy) return
    setBusy(true)
    try {
      const result = await request<{ refreshed: boolean }>(path, {
        method: 'DELETE',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ confirmed, preview }),
        redirect: 'error',
      })
      done(library.name, result?.refreshed ?? true)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Check Sonarr before retrying.')
      setConfirmed(false)
      setBusy(false)
    }
  }

  return (
    <dialog ref={dialog} aria-label="Confirm season deletion" onCancel={event => {
      if (busy) event.preventDefault()
      else close()
    }} className="m-auto w-full max-w-md space-y-4 rounded-xl border border-slate-700 bg-slate-900 p-6 text-sm text-slate-200 backdrop:bg-black/70">
      <h2 className="text-lg font-semibold">Unmonitor and delete Season {season} of {title}?</h2>
      {libraries.length > 1 && (
        <select aria-label="Sonarr instance" className="w-full rounded bg-slate-800 p-2" disabled={busy}
          value={id} onChange={event => {
            setId(event.target.value)
            setPreview(null)
            setConfirmed(false)
            setError('')
          }}>
          <option value="">Choose a Sonarr instance</option>
          {libraries.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select>
      )}
      {error ? <p role="alert" className="text-red-300">{error}</p> : library && (
        preview ? <>
          <p>{library.name} will stop monitoring this season and its episodes and delete{' '}
            <strong>{preview.fileIds.length} {preview.fileIds.length === 1 ? 'file' : 'files'} ({formatBytes(preview.sizeBytes)})</strong>.
            Other seasons will stay unchanged.</p>
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={confirmed} disabled={busy} onChange={e => setConfirmed(e.target.checked)} />
            I understand that Unpopularr cannot undo this.
          </label>
        </> : <p>Checking files on {library.name}…</p>
      )}
      <div className="flex justify-end gap-3">
        <button type="button" disabled={busy} onClick={close}>Cancel</button>
        <button type="button" disabled={!library || !confirmed || !preview || busy || !!error} onClick={remove}
          className="rounded-lg bg-red-700 px-3 py-2 font-medium text-white hover:bg-red-600 disabled:opacity-40">
          {busy ? 'Deleting…' : 'Unmonitor & delete'}
        </button>
      </div>
    </dialog>
  )
}
