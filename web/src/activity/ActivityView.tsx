import { useQuery } from '@tanstack/react-query'
import { request } from '../api/http'
import { PlaybackSyncPanel } from './PlaybackSyncPanel'
import { RefetchPanel } from './RefetchPanel'
import { SyncPanel } from './SyncPanel'
import { useOnline } from '../lib/useOnline'

export function ActivityView() {
  const online = useOnline()
  const { data } = useQuery({
    queryKey: ['version'],
    queryFn: () => request<{ version: string }>('/api/v1/version', { cache: 'no-store' }),
    enabled: online,
  })

  if (!online) {
    return <p className="text-sm text-slate-400">Connect to view live activity and run syncs.</p>
  }

  return (
    <div className="mx-auto max-w-3xl space-y-6">
      <h1 className="page-title">Activity</h1>
      <SyncPanel />
      <PlaybackSyncPanel />
      <RefetchPanel />
      {data && (
        <footer className="text-center text-sm text-slate-400">
          unpopularr v{data.version}
        </footer>
      )}
    </div>
  )
}
