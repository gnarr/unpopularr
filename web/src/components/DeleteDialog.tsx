import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'

interface Props {
  label: string
  title: string
  action: string
  children: ReactNode
  ready: boolean
  busy: boolean
  error?: string
  close: () => void
  remove: () => void
}

export function DeleteDialog({ label, title, action, children, ready, busy, error, close, remove }: Props) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [confirmed, setConfirmed] = useState(false)

  useLayoutEffect(() => {
    const element = dialog.current
    element?.showModal()
    return () => element?.close()
  }, [])

  const canDelete = ready && confirmed && !busy && !error
  return (
    <dialog ref={dialog} aria-label={label} onCancel={event => {
      if (busy) event.preventDefault()
      else close()
    }} className="m-auto w-full max-w-md space-y-4 rounded-xl border border-slate-700 bg-slate-900 p-6 text-sm text-slate-200 backdrop:bg-black/70">
      <h2 className="text-lg font-semibold [overflow-wrap:anywhere]">{title}</h2>
      {children}
      {error ? <p role="alert" className="text-red-300">{error}</p> : ready && (
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={confirmed} disabled={busy} onChange={e => setConfirmed(e.target.checked)} />
          I understand that Unpopularr cannot undo this.
        </label>
      )}
      <div className="flex justify-end gap-3">
        <button type="button" disabled={busy} onClick={close}>Cancel</button>
        <button type="button" disabled={!canDelete} onClick={() => { if (canDelete) remove() }}
          className="rounded-lg bg-red-700 px-3 py-2 font-medium text-white hover:bg-red-600 disabled:opacity-40">
          {busy ? 'Deleting…' : action}
        </button>
      </div>
    </dialog>
  )
}
