import { useState, type ReactNode } from 'react'
import { PlugZap, Trash2 } from 'lucide-react'
import { request } from '../api/http'

export interface Service {
  id: string
  base_url: string
  api_key?: string
}

export interface Library extends Service {
  allow_content_deletion?: boolean
  allow_season_deletion?: boolean
  kind: 'sonarr' | 'radarr' | 'lidarr'
  name: string
  external_url: string | null
}

export interface Schedule {
  interval_seconds: number
  run_on_startup: boolean
}

export interface Settings {
  revision: number
  refetch_enabled: boolean
  config: {
    server: { bind: string }
    database: { path: string }
    instances: Library[]
    sync: Schedule & { storage_interval_seconds: number }
    playback: (Service & Schedule & { provider: 'tautulli' | 'jellystat' })[]
    refetch: {
      search_interval_seconds: number
      retry_interval_seconds: number
      metadata_interval_seconds: number
      prowlarr: Service[]
      usenet_groups: Record<string, string>
    } | null
    media_probe: { path_mappings: { from: string; to: string }[] } | null
  }
}

export function settingsRequest(token: string, method = 'GET', body?: unknown) {
  return request<Settings>('/api/v1/settings' + (method === 'POST' ? '/test' : ''), {
    method,
    headers: { 'X-Unpopularr-Token': token, 'Content-Type': 'application/json' },
    cache: 'no-store',
    redirect: 'error',
    body: JSON.stringify(body),
  })
}

export function Field({ label, hint, value, onChange, type = 'text', optional, placeholder }: {
  label: string
  hint: string
  value: string
  onChange: (s: string) => void
  type?: 'text' | 'password' | 'url' | 'number'
  optional?: boolean
  placeholder?: string
}) {
  return (
    <label className="block min-w-0 text-sm font-medium">
      {label}
      <input className="control my-1.5 min-h-10 w-full text-base sm:text-sm"
        aria-label={label} required={!optional} type={type} autoComplete={type === 'password' ? 'new-password' : 'off'}
        value={value} placeholder={placeholder} onChange={e => onChange(e.target.value)}
        min={type === 'number' ? 1 : undefined} max={type === 'number' ? 31536000 : undefined} />
      <span className="block text-xs font-normal leading-5 text-slate-400">{hint}</span>
    </label>
  )
}

export function Interval({ label, hint, value, change }: {
  label: string; hint: string; value: number; change: (n: number) => void
}) {
  return <Field type="number" label={label + ' (seconds)'} hint={hint}
    value={value ? String(value) : ''} onChange={s => change(Number(s))} />
}

export function Toggle({ label, hint, enabled, change }: {
  label: string; hint: string; enabled: boolean; change: (checked: boolean) => void
}) {
  return (
    <label className="flex cursor-pointer items-start gap-3 text-sm font-medium">
      <input type="checkbox" className="mt-0.5 shrink-0" aria-label={label} checked={enabled}
        onChange={e => change(e.target.checked)} />
      <span>{label}<span className="mt-1 block text-xs font-normal leading-5 text-slate-400">{hint}</span></span>
    </label>
  )
}

export function ScheduleFields({ value, update }: { value: Schedule; update: (patch: Partial<Schedule>) => void }) {
  return (
    <div className="grid gap-4 sm:grid-cols-2">
      <Interval label="Sync interval" hint="How often to import changes. Longer intervals reduce API traffic."
        value={value.interval_seconds} change={interval_seconds => update({ interval_seconds })} />
      <Toggle label="Run on startup" hint="Refresh data when Unpopularr starts instead of waiting for the first interval."
        enabled={value.run_on_startup} change={run_on_startup => update({ run_on_startup })} />
    </div>
  )
}

export function Remove({ onClick, label }: { onClick: () => void; label: string }) {
  return <button type="button" className="flex items-center gap-1 rounded p-2 text-xs text-rose-300 hover:bg-rose-400/10"
    aria-label={'Remove ' + label} onClick={onClick}><Trash2 size={14} /> Remove</button>
}

export function Connection({ kind, value, update, remove, token, saved, children }: {
  kind: string
  value: Service
  update: (patch: Partial<Service>) => void
  remove?: () => void
  token: string
  saved: Service[]
  children?: ReactNode
}) {
  const [test, setTest] = useState<{ value: Service; message: string; ok?: boolean }>()
  const hasKey = saved.some(s => s.id === value.id && s.base_url === value.base_url)
  const result = test?.value === value ? test : undefined
  const name = kind[0].toUpperCase() + kind.slice(1)
  async function validate() {
    setTest({ value, message: 'Connecting…' })
    try {
      await settingsRequest(token, 'POST', { kind, id: value.id, base_url: value.base_url, api_key: value.api_key })
      setTest({ value, message: 'Connected to ' + name, ok: true })
    } catch (error) {
      setTest({ value, message: error instanceof Error ? error.message : 'Connection failed', ok: false })
    }
  }
  return (
    <fieldset className="min-w-0 space-y-4 rounded-xl border border-slate-800 bg-slate-950/40 p-4" aria-label={name + ' ' + value.id}>
      <div className="flex items-center justify-between gap-2">
        <h3 className="font-semibold">{name}</h3>
        {remove && <Remove label={name + ' ' + value.id} onClick={remove} />}
      </div>
      <div className="grid gap-4 sm:grid-cols-2">
        <Field label="Service ID" hint="Stable identifier for this source. Use letters, numbers, dashes or underscores."
          value={value.id} onChange={id => update({ id })} />
        {children}
        <Field type="url" label="API address" hint="Direct service URL as seen by Unpopularr. Include any proxy path, without /api."
          placeholder={'http://' + kind + ':port'} value={value.base_url} onChange={base_url => update({ base_url })} />
        <Field type="password" optional={hasKey} label="API key"
          placeholder={hasKey ? 'Saved ••••••••' : 'Enter API key'}
          hint={hasKey ? 'Authorizes API requests. Leave blank to keep the saved key.' : 'Authorizes API requests. A new service ID or address requires its own key.'}
          value={value.api_key ?? ''} onChange={api_key => update({ api_key })} />
      </div>
      <div className="flex flex-wrap items-center gap-3">
        <button type="button" className="control" disabled={!value.base_url || (!hasKey && !value.api_key) || (result && result.ok === undefined)} onClick={validate}>
          <PlugZap size={15} /> Test connection
        </button>
        {result && <span role="status" className={result.ok === false ? 'text-sm text-rose-300' : 'text-sm text-teal-300'}>{result.message}</span>}
      </div>
    </fieldset>
  )
}
