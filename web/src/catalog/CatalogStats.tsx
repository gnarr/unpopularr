import { useMemo } from 'react'
import { CirclePlay, HardDrive, Layers3 } from 'lucide-react'
import { useStorage } from '../api/queries'
import { useOnline } from '../lib/useOnline'
import type { ContentItem } from '../api/types'
import { isNeverPlayed } from '../lib/content'
import { formatBytes } from '../lib/format'
import { mediaTypes } from '../components/TypeBadge'
import { ALL_TYPES } from './catalogSettings'

export function CatalogStats({ items, hasPlayback }: { items: ContentItem[]; hasPlayback: boolean }) {
  const { sizes, total, unused, count } = useMemo(() => {
    const sizes = { movie: 0, series: 0, artist: 0 }
    let total = 0
    let unused = 0
    let count = 0
    for (const item of items) {
      sizes[item.contentType] += item.sizeOnDiskBytes
      total += item.sizeOnDiskBytes
      if (isNeverPlayed(item)) {
        count++
        unused += item.sizeOnDiskBytes
      }
    }
    return { sizes, total, unused, count }
  }, [items])

  return (
    <div className="grid gap-3 sm:gap-4 md:grid-cols-[2fr_1fr_1fr]">
      <section className="panel p-3 sm:p-5">
        <div className="flex items-center justify-between gap-2">
          <h2 className="metric"><HardDrive /> Library size</h2>
          <strong className="text-xl font-semibold tracking-tight text-white">{formatBytes(total)}</strong>
        </div>
        <div className="my-2 sm:my-3 flex h-2.5 gap-1 overflow-hidden rounded-full bg-slate-800">
          {ALL_TYPES.filter(type => sizes[type] > 0).map(type => (
            <div key={type} className={`rounded-sm bg-current ${mediaTypes[type].color}`}
              style={{ flex: sizes[type] }} />
          ))}
        </div>
        <div className="flex flex-wrap justify-between gap-2 text-xs">
          {ALL_TYPES.map(type => (
            <span className="flex items-center gap-1.5 text-slate-400" key={type}>
              <span className={`size-2 rounded-full bg-current ${mediaTypes[type].color}`} />
              {mediaTypes[type].plural}
              <span className="text-slate-200">{formatBytes(sizes[type])}</span>
            </span>
          ))}
        </div>
        <StorageSummary />
      </section>
      {hasPlayback ? (
        <div className="col-span-1 grid grid-cols-2 gap-3 sm:gap-4 md:col-span-2">
          <section className="panel flex flex-col justify-between gap-1 p-3 sm:gap-2 sm:p-5">
            <h2 className="metric"><CirclePlay /> Never played</h2>
            <strong className="number">{count.toLocaleString()}</strong>
            <p className="text-xs text-slate-400">{Math.round(count / items.length * 100)}% of catalog</p>
          </section>
          <section className="panel flex flex-col justify-between gap-1 p-3 sm:gap-2 sm:p-5" title="Space used by items with no recorded plays">
            <h2 className="metric"><Layers3 /> Reclaimable</h2>
            <strong className="number text-amber-300">{formatBytes(unused)}</strong>
            <p className="text-xs text-slate-400">{total ? Math.round(unused / total * 100) : 0}% of library size</p>
          </section>
        </div>
      ) : (
        <p className="panel flex items-center p-5 text-sm text-slate-400 md:col-span-2">
          Connect Tautulli or Jellystat to see never-played items and how much space they use.
        </p>
      )}
    </div>
  )
}

function StorageSummary() {
  const { data, isPending, isError } = useStorage()
  const online = useOnline()
  const capacity = data?.capacity
  const available = capacity && capacity.totalBytes > 0 && online && !isError
  const percent = available ? Math.round(capacity.availableBytes / capacity.totalBytes * 100) : 0

  return (
    <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-slate-800 pt-3 text-xs text-slate-400 tabular-nums">
      {available ? (
        <>
          <span>Total storage <strong className="ml-1 font-semibold text-slate-100">{formatBytes(capacity.totalBytes)}</strong></span>
          <span className="flex items-center gap-1.5">
            Available
            <strong className="font-semibold text-slate-100">{formatBytes(capacity.availableBytes)}</strong>
            <span className={`rounded-md px-1.5 py-0.5 font-medium ${percent < 10 ? 'bg-amber-400/10 text-amber-300' : 'bg-emerald-400/10 text-emerald-300'}`}>{percent}%</span>
          </span>
          {capacity.estimated && (
            <span className="w-full">Estimates assume drives with the same path and capacity are shared.</span>
          )}
          {capacity.partial && <span className="w-full text-amber-300">Some media drives could not be checked.</span>}
        </>
      ) : (
        <span>{!online ? 'Storage unavailable offline' : isPending ? 'Checking storage…' : 'Storage unavailable'}</span>
      )}
    </div>
  )
}
