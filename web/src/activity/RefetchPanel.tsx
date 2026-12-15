import { RefreshCw } from 'lucide-react'
import { useRefetchActivity } from '../api/refetch'
import { absoluteTime } from '../lib/format'

export function RefetchPanel() {
  const { data, isError } = useRefetchActivity()
  if (!data && !isError) return null

  return (
    <section className="panel p-4">
      <h2 className="mb-3 flex items-center gap-2 font-semibold text-slate-100">
        <RefreshCw size={18} className="text-indigo-400" /> Refetch scheduler
      </h2>
      {data ? (
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm text-slate-300">
          <dt className="text-slate-400">Current target</dt>
          <dd className="break-all">{data.currentTarget ?? 'Idle'}</dd>
          {data.currentTarget && <>
            <dt className="text-slate-400">Searches completed</dt>
            <dd>{data.completedSearches}</dd>
          </>}
          <dt className="text-slate-400">Coverage</dt>
          <dd>
            {data.rated} rated · {data.unrated} unrated · {data.failures} failed
            {data.rated + data.unrated > 0 && (
              <progress className="mt-2 block h-2 w-full accent-indigo-400" aria-label="Rated items"
                value={data.rated} max={data.rated + data.unrated} />
            )}
          </dd>
          <dt className="text-slate-400">Oldest score</dt>
          <dd>{data.oldestScoreAt ? absoluteTime(data.oldestScoreAt) : '—'}</dd>
          <dt className="text-slate-400">Next search</dt>
          <dd>{data.nextSearchAt ? absoluteTime(data.nextSearchAt) : 'No eligible targets'}</dd>
        </dl>
      ) : <p className="text-sm text-amber-300">Couldn’t load the Refetch scheduler.</p>}
    </section>
  )
}
