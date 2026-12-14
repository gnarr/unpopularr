import { useQuery } from '@tanstack/react-query'
import { request } from '../api/http'
import { PlaybackSyncPanel } from './PlaybackSyncPanel'
import { RefetchPanel } from './RefetchPanel'
import { SyncPanel } from './SyncPanel'

export function ActivityView() {
  const { data } = useQuery({
    queryKey: ['version'],
    queryFn: () => request<{ version: string }>('/api/v1/version', { cache: 'no-store' }),
  })

  return (
    <div className="mx-auto max-w-3xl space-y-6">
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
