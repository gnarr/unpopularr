import { useState } from 'react'
import { DeleteDialog } from './DeleteDialog'
import type { InstanceRow } from './InstanceTable'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Trash2 } from 'lucide-react'
import { useNavigate } from 'react-router'
import { request } from '../api/http'
import { queryKeys } from '../api/queryKeys'
import type { ContentType, InstanceReference, PlaybackMetrics } from '../api/types'
import { InstanceChips } from './InstanceChips'
import { StatCard } from './StatCard'
import { TypeBadge } from './TypeBadge'
import { absoluteTime, formatBytes, formatDuration, relativeTime } from '../lib/format'
import { POPULARITY_HINT, RECLAIM_HINT } from '../lib/content'

interface DetailHeaderCardProps {
  contentId: number | string
  type: ContentType
  displayName: string
  // Omitted for artists — Lidarr doesn't model a year.
  year?: number
  instanceDetails: InstanceRow[]
  sizeOnDiskBytes: number
  fileCount: number
  // Oldest acquisition date across instances; null when nothing reports one.
  addedAt: string | null
  playback: PlaybackMetrics | null
  // Null when playback is unavailable, like `playback`.
  popularityScore: number | null
  // Null when any input is unknown, not only playback.
  reclaimScore: number | null
}

export function DetailHeaderCard({
  contentId,
  type,
  displayName,
  year,
  instanceDetails,
  sizeOnDiskBytes,
  fileCount,
  addedAt,
  playback,
  popularityScore,
  reclaimScore,
}: DetailHeaderCardProps) {
  const [selectedId, setSelectedId] = useState<string>()
  const selected = instanceDetails.find(row => row.instance.id === selectedId)
  const client = useQueryClient()
  const navigate = useNavigate()
  const deletion = useMutation({
    mutationFn: (instance: InstanceReference) => request<{ removedCopies: number }>(
      `/api/v1/content/${type}/${encodeURIComponent(contentId)}?instance=${encodeURIComponent(instance.id)}`,
      {
        method: 'DELETE',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ confirmed: true }),
        redirect: 'error',
      },
    ),
    onSuccess: result => {
      setSelectedId(undefined)
      void client.invalidateQueries({ queryKey: queryKeys.content })
      void client.invalidateQueries({ queryKey: queryKeys.storage })
      void client.invalidateQueries({ queryKey: ['refetch'] })
      const queryKey = [type, contentId]
      if (instanceDetails.length <= (result?.removedCopies ?? 1)) {
        client.removeQueries({ queryKey })
        void navigate('/', { replace: true })
      } else {
        return client.invalidateQueries({ queryKey })
      }
    },
  })
  const files = {
    series: 'all episode files and series folders',
    movie: 'the movie files and movie folder',
    artist: 'all track files and the artist folder',
  }[type]
  const neverPlayed = playback !== null && playback.playCount === 0

  return (
    <section className="panel">
      <header className="flex flex-wrap items-center gap-3 border-b border-slate-800 px-5 py-5">
        <TypeBadge type={type} />
        <h1 className="page-title [overflow-wrap:anywhere]">
          {displayName} {year !== undefined && <span className="text-slate-500">({year})</span>}
        </h1>
        <div className="ml-auto">
          <InstanceChips instances={instanceDetails.map(row => row.instance)} action={instance => (
            <button type="button" className="inline-flex items-center gap-1 rounded px-2 py-1 text-red-300 hover:bg-red-950 disabled:opacity-50"
              aria-label={`Delete ${displayName} from ${instance.name}`}
              disabled={deletion.isPending}
              onClick={() => {
                deletion.reset()
                setSelectedId(instance.id)
              }}>
              <Trash2 size={14} /> Delete
            </button>
          )} />
          {selected && (
            <DeleteDialog key={`${type}:${contentId}:${selectedId}`} label={`Confirm ${type} deletion`}
              title={`Delete ${displayName} from ${selected.instance.name}?`} action={`Delete ${type}`}
              ready busy={deletion.isPending} error={deletion.error?.message}
              close={() => setSelectedId(undefined)} remove={() => deletion.mutate(selected.instance)}>
              <p>This will delete the {type}, including {files}. The last sync reported{' '}
                <strong>{selected.fileCount.toLocaleString()} {selected.fileCount === 1 ? 'file' : 'files'} ({formatBytes(selected.sizeOnDiskBytes)})</strong>.
              </p>
              {instanceDetails.length > 1 && <p>Other libraries that share this item or its files will also be affected.</p>}
            </DeleteDialog>
          )}
        </div>
      </header>
      <div className="grid grid-cols-2 gap-2 p-3 sm:grid-cols-3 lg:grid-cols-6">
        <StatCard label="Total size" value={formatBytes(sizeOnDiskBytes)} />
        <StatCard label="Files" value={fileCount.toLocaleString()} />
        {playback !== null && (
          <>
            <StatCard
              label="Plays"
              value={neverPlayed ? 'Never' : playback.playCount.toLocaleString()}
              accent={neverPlayed}
            />
            <StatCard
              label="Watch time"
              value={neverPlayed ? '—' : formatDuration(playback.playDurationSeconds)}
            />
          </>
        )}
        {popularityScore !== null && (
          <StatCard label="Popularity" value={`${popularityScore} / 100`} hint={POPULARITY_HINT} />
        )}
        {reclaimScore !== null && (
          <StatCard label="Reclaim" value={`${reclaimScore} / 100`} hint={RECLAIM_HINT} />
        )}
      </div>
      {(addedAt !== null || playback?.lastPlayedAt) && (
        <div className="flex flex-wrap gap-x-4 border-t border-slate-800 px-4 py-2 text-sm text-slate-400">
          {addedAt !== null && (
            <span>
              Added{' '}
              <span className="text-slate-200" title={absoluteTime(addedAt)}>
                {relativeTime(addedAt)}
              </span>
            </span>
          )}
          {playback?.lastPlayedAt && (
            <span>
              Last played{' '}
              <span className="text-slate-200" title={absoluteTime(playback.lastPlayedAt)}>
                {relativeTime(playback.lastPlayedAt)}
              </span>
            </span>
          )}
        </div>
      )}
    </section>
  )
}
