import type { RefetchChild, RefetchSummary } from '../api/refetch'
import { absoluteTime, relativeTime } from '../lib/format'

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
