import { useState, type FormEvent, type ReactNode } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Clock, FolderSearch, KeyRound, LibraryBig, Lock, Play, Plus, RefreshCw, Save, Server } from 'lucide-react'
import { Button } from '../components/Button'
import { useOnline } from '../lib/useOnline'
import { Connection, Field, Interval, Remove, ScheduleFields, Toggle, settingsRequest, type Library, type Settings } from './fields'

const sections = [
  ['libraries', 'Libraries', LibraryBig],
  ['sync', 'Library sync', Clock],
  ['playback', 'Playback', Play],
  ['refetch', 'Refetch scores', RefreshCw],
  ['probe', 'Media files', FolderSearch],
  ['server', 'Server & storage', Server],
] as const

function Section({ index, children }: { index: number; children: ReactNode }) {
  const [id, title, Icon] = sections[index]
  return (
    <section id={id} className="panel scroll-mt-20 space-y-5 p-4 sm:p-6">
      <h2 className="flex items-center gap-2 text-lg font-semibold"><Icon size={19} className="text-indigo-400" />{title}</h2>
      {children}
    </section>
  )
}

function Add({ children, onClick }: { children: ReactNode; onClick: () => void }) {
  return <button className="control" type="button" onClick={onClick}><Plus size={15} />{children}</button>
}

function replace<T>(items: T[], index: number, patch: Partial<T>) {
  return items.map((item, i) => i === index ? { ...item, ...patch } : item)
}

function nextId(prefix: string, services: { id: string }[]) {
  let id = prefix
  for (let i = 2; services.some(s => s.id === id); i++) id = prefix + '-' + i
  return id
}

const defaultRefetch = {
  search_interval_seconds: 300, retry_interval_seconds: 3600,
  metadata_interval_seconds: 21600, prowlarr: [], usenet_groups: {},
}

export function SettingsView() {
  const online = useOnline()
  const queryClient = useQueryClient()
  const [token, setToken] = useState('')
  const [original, setOriginal] = useState<Settings>()
  const [draft, setDraft] = useState<Settings>()
  const [groups, setGroups] = useState<[string, string][]>([])
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')

  function reset(data?: Settings) {
    setDraft(data)
    setGroups(Object.entries(data?.config.refetch?.usenet_groups ?? {}))
    setError('')
    setNotice('')
  }

  async function submit(event: FormEvent) {
    event.preventDefault()
    setError('')
    setNotice('')
    setBusy(true)
    try {
      if (draft && original) {
        const old = original.config
        const { instances, playback, server, database, refetch } = draft.config
        const destructive = old.instances.some(item => !instances.some(next => item.id === next.id && item.kind === next.kind))
          || old.playback.some(item => !playback.some(next => item.id === next.id && item.provider === next.provider))
        if (destructive && !window.confirm('Removing or changing a source ID deletes its imported data and history. Continue?')) return
        const usenet_groups = Object.fromEntries(groups)
        if (Object.keys(usenet_groups).length !== groups.length) throw new Error('Use each indexer only once.')
        const updated = {
          ...draft.config,
          refetch: refetch || groups.length ? { ...(refetch ?? defaultRefetch), usenet_groups } : null,
        }
        await settingsRequest(token, 'PUT', { ...draft, config: updated })
        const restart = old.server.bind !== server.bind || old.database.path !== database.path
        const saved = await settingsRequest(token)
        if (!saved || saved.revision <= original.revision) throw new Error('Settings saved. Reopen Settings after the service reloads.')
        setOriginal(saved)
        reset(saved)
        setNotice(restart ? 'Saved. Restart Unpopularr to apply server and storage changes.' : 'Settings saved. Run a sync in Activity to refresh imported data.')
        void queryClient.invalidateQueries()
      } else {
        const data = await settingsRequest(token)
        if (!data) throw new Error('Settings unavailable')
        setOriginal(data)
        reset(data)
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Unable to access Settings')
    } finally {
      setBusy(false)
    }
  }

  if (!online) return <p>Connect to the server to manage settings.</p>
  if (!draft || !original) return (
    <form className="panel mx-auto mt-8 max-w-md space-y-5 p-6" onSubmit={submit}>
      <KeyRound className="text-indigo-400" />
      <h1 className="page-title">Settings</h1>
      <Field label="Settings token" type="password" value={token} onChange={setToken}
        hint="Enter the value of UNPOPULARR_SETTINGS_TOKEN if you set it." />
      {error && <p role="alert" className="text-sm text-rose-300">{error}</p>}
      <Button disabled={busy}>Unlock settings</Button>
      <div className="space-y-2 border-t border-slate-800 pt-4 text-sm text-slate-300">
        <h2 className="font-medium text-slate-100">Need the generated token?</h2>
        <p>If you left the variable unset, read the <code>.settings-token</code> file beside the original database. The startup log shows its exact path.</p>
        <p>For Docker, run this on the host with your container name and file path.</p>
        <code className="block rounded-lg bg-slate-950 p-3 text-xs wrap-anywhere select-all">docker exec unpopularr cat /app/data/unpopularr.db.settings-token</code>
        <p>Paste the output above and keep it private.</p>
      </div>
    </form>
  )

  const dirty = JSON.stringify(draft) !== JSON.stringify(original) ||
    JSON.stringify(groups) !== JSON.stringify(Object.entries(original.config.refetch?.usenet_groups ?? {}))
  const { instances, playback, sync, media_probe, server, database } = draft.config
  const refetch = draft.config.refetch ?? defaultRefetch
  const mappings = media_probe?.path_mappings ?? []
  const prowlarr = refetch.prowlarr
  function update(patch: Partial<Settings['config']>) {
    setDraft(prev => prev && ({ ...prev, config: { ...prev.config, ...patch } }))
  }
  function score(patch: Partial<typeof refetch>) {
    update({ refetch: { ...refetch, ...patch } })
  }
  function addPlayback(provider: 'tautulli' | 'jellystat') {
    const id = nextId(provider, playback)
    update({ playback: [...playback, { provider, id, base_url: '', interval_seconds: 21600, run_on_startup: true }] })
  }

  function addLibrary(kind: Library['kind']) {
    const id = nextId(kind, instances)
    const name = id[0].toUpperCase() + id.slice(1)
    update({ instances: [...instances, { kind, id, name, base_url: '', external_url: null }] })
  }

  return (
    <form onSubmit={submit} onChange={() => setError('')} className="mx-auto max-w-6xl space-y-5">
      <div className="flex items-center justify-between">
        <h1 className="page-title">Settings</h1>
        <button className="control" type="button" disabled={busy}
          onClick={() => { reset(); setOriginal(undefined); setToken('') }}><Lock size={14} /> Lock</button>
      </div>
      <div className="grid items-start gap-5 lg:grid-cols-[210px_minmax(0,1fr)]">
        <nav aria-label="Settings sections" className="flex flex-wrap gap-1 lg:sticky lg:top-24 lg:flex-col">
          {sections.map(([id, title, Icon]) =>
            <a key={id} href={'#' + id} className="filter"><Icon size={16} />{title}</a>)}
        </nav>
        <fieldset className="min-w-0 space-y-5" disabled={busy}>
          <Section index={0}>
            <p className="text-sm text-slate-400">Connect at least one source. Sonarr imports series, Radarr imports movies and Lidarr imports music.</p>
            {instances.map((item, i) => {
              const patch = (change: Partial<Library>) => update({ instances: replace(instances, i, change) })
              return (
                <Connection key={i} kind={item.kind} token={token} value={item}
                  saved={original.config.instances.filter(s => s.kind === item.kind)} update={patch}
                  remove={() => update({ instances: instances.filter((_, j) => j !== i) })}>
                  <Field label="Display name" hint="Identifies this library in the catalog and sync results."
                    value={item.name} onChange={name => patch({ name })} />
                  <Field label="Browser address" hint="Optional public URL for catalog links when the API address is internal."
                    type="url" optional value={item.external_url ?? ''} onChange={s => patch({ external_url: s || null })} />
                  <Toggle label="Allow content deletion"
                    hint="Anyone who can reach Unpopularr can delete entire items, including their files and folders, from this library without signing in."
                    enabled={!!item.allow_content_deletion} change={allow_content_deletion => patch({ allow_content_deletion })} />
                  {item.kind === 'sonarr' && (
                    <Toggle label="Allow season deletion"
                      hint="Anyone who can reach Unpopularr can unmonitor seasons and delete their files on this Sonarr instance without signing in."
                      enabled={!!item.allow_season_deletion} change={allow_season_deletion => patch({ allow_season_deletion })} />
                  )}
                </Connection>
              )
            })}
            <div className="flex flex-wrap gap-2">
              <Add onClick={() => addLibrary('sonarr')}>Add Sonarr</Add>
              <Add onClick={() => addLibrary('radarr')}>Add Radarr</Add>
              <Add onClick={() => addLibrary('lidarr')}>Add Lidarr</Add>
            </div>
          </Section>
          <Section index={1}>
            <ScheduleFields value={sync} update={patch => update({ sync: { ...sync, ...patch } })} />
            <Interval label="Storage refresh interval" hint="Check available space while the catalog is open. Defaults to 300 seconds (5 minutes)."
              value={sync.storage_interval_seconds} change={storage_interval_seconds => update({ sync: { ...sync, storage_interval_seconds } })} />
          </Section>
          <Section index={2}>
            <p className="text-sm text-slate-400">Add Tautulli for Plex and one Jellystat connection per Jellyfin or Emby server. Plays from all connections count toward the same titles.</p>
            {playback.map((item, i) => {
              const patch = (change: Partial<typeof item>) => update({ playback: replace(playback, i, change) })
              return (
                <Connection key={i} kind={item.provider} token={token} value={item}
                  saved={original.config.playback.filter(s => s.provider === item.provider)} update={patch}
                  remove={() => update({ playback: playback.filter((_, j) => j !== i) })}>
                  <ScheduleFields value={item} update={patch} />
                </Connection>
              )
            })}
            <div className="flex flex-wrap gap-2">
              <Add onClick={() => addPlayback('tautulli')}>Add Tautulli</Add>
              <Add onClick={() => addPlayback('jellystat')}>Add Jellystat</Add>
            </div>
          </Section>
          <Section index={3}>
            <Toggle label="Calculate Refetch scores" hint="Search for available releases to estimate how easily you could download each item again. Turning this off stops searches and keeps your settings."
              enabled={draft.refetch_enabled} change={on => setDraft({ ...draft, refetch_enabled: on, config: { ...draft.config, refetch } })} />
            <div className="grid gap-4 sm:grid-cols-3">
              <Interval label="Search interval" hint="Space release searches apart to limit indexer traffic."
                value={refetch.search_interval_seconds} change={search_interval_seconds => score({ search_interval_seconds })} />
              <Interval label="Retry interval" hint="Wait this long before retrying a failed search."
                value={refetch.retry_interval_seconds} change={retry_interval_seconds => score({ retry_interval_seconds })} />
              <Interval label="Metadata interval" hint="Refresh indexer information to keep scoring accurate."
                value={refetch.metadata_interval_seconds} change={metadata_interval_seconds => score({ metadata_interval_seconds })} />
            </div>
            <p className="text-sm text-slate-400">Optional Prowlarr connections identify indexers for scoring. Searches still run through your library apps.</p>
            {prowlarr.map((item, i) =>
              <Connection key={i} token={token} kind="prowlarr" saved={original.config.refetch?.prowlarr ?? []} value={item}
                update={patch => score({ prowlarr: replace(prowlarr, i, patch) })}
                remove={() => score({ prowlarr: prowlarr.filter((_, j) => i !== j) })} />)}
            <Add onClick={() => score({ prowlarr: [...prowlarr, { id: nextId('prowlarr', prowlarr), base_url: '' }] })}>Add Prowlarr</Add>
            <p className="text-sm text-slate-400">Group indexers that share Usenet access so they count as a single source.</p>
            {groups.map(([key, name], i) =>
              <div key={i} className="grid items-start gap-2 sm:grid-cols-[1fr_1fr_auto]">
                <Field label="Indexer" hint="Use the library ID and its numeric indexer ID, e.g. radarr/3." value={key}
                  onChange={s => setGroups(groups.map((pair, j) => i === j ? [s, name] : pair))} />
                <Field label="Group" hint="Use the same name for indexers sharing Usenet access to avoid double counting." value={name}
                  onChange={s => setGroups(groups.map((pair, j) => i === j ? [key, s] : pair))} />
                <Remove label="group" onClick={() => setGroups(groups.filter((_, j) => i !== j))} />
              </div>)}
            <Add onClick={() => setGroups([...groups, ['', '']])}>Add Usenet group</Add>
          </Section>
          <Section index={4}>
            <Toggle label="Check file timestamps" hint="Recover earlier acquisition dates after library rebuilds. Mount media read-only and map paths only if they differ."
              enabled={!!media_probe} change={on => update({ media_probe: on ? original?.config.media_probe ?? { path_mappings: [] } : null })} />
            {mappings.map((pair, i) =>
              <div key={i} className="grid items-start gap-2 sm:grid-cols-[1fr_1fr_auto]">
                <Field label="Library path" hint="Absolute prefix reported by the library app." value={pair.from}
                  onChange={from => update({ media_probe: { path_mappings: replace(mappings, i, { from }) } })} />
                <Field label="Mounted path" hint="Where Unpopularr can read those files. The longest matching prefix wins." value={pair.to}
                  onChange={to => update({ media_probe: { path_mappings: replace(mappings, i, { to }) } })} />
                <Remove label="mapping" onClick={() => update({ media_probe: { path_mappings: mappings.filter((_, j) => i !== j) } })} />
              </div>)}
            {media_probe && <Add onClick={() => update({ media_probe: { path_mappings: [...mappings, { from: '', to: '' }] } })}>Add path mapping</Add>}
          </Section>
          <Section index={5}>
            <p className="text-sm text-amber-200">These changes require a server restart. Incorrect values can prevent startup.</p>
            <div className="grid gap-4 sm:grid-cols-2">
              <Field label="Bind address" hint="IP and port for the web server. Use a trusted interface or an authenticated proxy."
                value={server.bind} onChange={bind => update({ server: { bind } })} />
              <Field label="Database path" hint="SQLite file for the catalog and history. Changing this opens a different file and does not move data."
                value={database.path} onChange={path => update({ database: { path } })} />
            </div>
          </Section>
        </fieldset>
      </div>
      <div className="panel sticky bottom-2 z-10 flex flex-wrap items-center justify-end gap-3 p-3 shadow-xl">
        <p role={error ? 'alert' : 'status'} className={'mr-auto text-sm [overflow-wrap:anywhere] ' + (error ? 'text-rose-300' : notice && !dirty ? 'text-teal-300' : 'text-slate-400')}>
          {error || (dirty ? 'Saving restarts background tasks and interrupts active syncs.' : notice || 'No unsaved changes')}
        </p>
        <button type="button" className="control" disabled={busy || !dirty} onClick={() => reset(original)}>Discard edits</button>
        <Button disabled={busy || !dirty}><Save size={16} />{busy ? 'Saving…' : 'Save settings'}</Button>
      </div>
    </form>
  )
}
