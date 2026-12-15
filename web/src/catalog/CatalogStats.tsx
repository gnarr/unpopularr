import { useMemo } from 'react'
import { CirclePlay, HardDrive, Layers3 } from 'lucide-react'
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
        <div className="my-2 sm:my-4 flex h-2.5 gap-1 overflow-hidden rounded-full bg-slate-800">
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
          Connect Tautulli to see never-played items and how much space they use.
        </p>
      )}
    </div>
  )
}
