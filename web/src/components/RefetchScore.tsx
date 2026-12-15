import type { ReactNode } from 'react'
import { useQueueRefetch, type RefetchChild, type RefetchDetails, type RefetchSummary } from '../api/refetch'
import type { ContentType } from '../api/types'
import { absoluteTime, relativeTime } from '../lib/format'
import { useOnline } from '../lib/useOnline'
import { Button } from './Button'

export const REFETCH_HINT = 'Estimated ability to reacquire a suitable copy, from 0 to 100.'

const SOURCE_LABELS = {
  private: 'Private torrent',
  semiPrivate: 'Semi-private torrent',
  public: 'Public torrent',
  unknown: 'Torrent with unknown privacy',
  usenet: 'Usenet',
}

export function RefetchScore({ summary }: { summary: RefetchSummary }) {
  return (
    <span className="text-sm text-slate-400" title={REFETCH_HINT}>
      Refetch <strong className="tabular-nums text-slate-100">{summary.score ?? 'Unknown'}</strong>
      {summary.scoredAt && (
        <span title={absoluteTime(summary.scoredAt)}> · {relativeTime(summary.scoredAt)}</span>
      )}
      {summary.total > 0 && <span> · {summary.covered}/{summary.total} rated</span>}
      {summary.failures > 0 && (
        <span className="text-amber-300"> · {summary.failures === 1 ? 'Search failed' : `${summary.failures} failed`}</span>
      )}
    </span>
  )
}

export function RefetchControls({ kind, id, details, children }: {
  kind: ContentType
  id: number | string
  details?: RefetchDetails | null
  children?: ReactNode
}) {
  const queue = useQueueRefetch(kind, id)
  const online = useOnline()
  if (!details || details.summary.total === 0) return null

  const queued = details.queued > 0
  const action = details.summary.score === null ? 'Calculate Refetch score' : 'Recalculate Refetch score'
  return (
    <div className="panel flex flex-wrap items-start justify-between gap-x-4 gap-y-2 p-4 [overflow-wrap:anywhere]">
      <div className="py-1.5">{children ?? <RefetchScore summary={details.summary} />}</div>
      <div>
        <Button type="button" disabled={!online || queued || queue.isPending} onClick={() => queue.mutate()}>
          <span aria-live="polite">
            {queue.isPending ? 'Queueing…' : queued ? 'Refetch score queued' : action}
          </span>
        </Button>
        {queue.isError && !queued && (
          <p role="alert" className="mt-1 text-sm text-amber-300">Couldn’t queue the Refetch score.</p>
        )}
      </div>
    </div>
  )
}

export function RefetchEvidence({ child }: { child: RefetchChild }) {
  return (
    <details className="text-sm text-slate-400">
      <summary className="cursor-pointer"><RefetchScore summary={child.summary} /></summary>
      {child.failure && (
        <p className="mt-2 text-amber-300">
          {child.failure.message} · Failed {absoluteTime(child.failure.failedAt)}
          {' · '}Retry after {absoluteTime(child.failure.retryAt)}
        </p>
      )}
      {child.samples.length === 0 && !child.failure && <p className="mt-2">Awaiting search.</p>}
      {child.samples.map((sample) => (
        <div key={sample.episode ?? 'item'} className="my-2">
          <div className="text-slate-200">
            {sample.episode !== null ? `Episode ${sample.episode} · ` : ''}
            {sample.instanceId} · {sample.score}/100 · {absoluteTime(sample.scoredAt)}
          </div>
          {sample.evidence.length === 0 ? (
            <p>No suitable releases with positive evidence.</p>
          ) : (
            <ul className="ml-4 list-disc">
              {sample.evidence.map((source, index) => (
                <li key={index}>
                  {source.indexer} · {SOURCE_LABELS[source.source]}
                  {source.seeders !== null && ` · ${source.seeders} seeders`}
                  {' · '}{source.contribution.toFixed(2)} evidence
                </li>
              ))}
            </ul>
          )}
        </div>
      ))}
    </details>
  )
}
