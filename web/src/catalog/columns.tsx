import {
  createColumnHelper,
  createSortedRowModel,
  metaHelper,
  rowSortingFeature,
  sortFns,
  tableFeatures,
  type ColumnDef,
} from '@tanstack/react-table'
import { Link } from 'react-router'
import type { ContentItem } from '../api/types'
import type { RefetchSummary } from '../api/refetch'
import {
  POPULARITY_HINT,
  RECLAIM_HINT,
  detailCount,
  detailLabel,
  detailPath,
  isNeverPlayed,
  rowId,
  year,
} from '../lib/content'
import { absoluteTime, formatAge, formatBytes, formatDuration, relativeTime } from '../lib/format'
import { TypeBadge } from '../components/TypeBadge'
import { InstanceChips } from '../components/InstanceChips'
import { REFETCH_HINT } from '../components/RefetchScore'

export const catalogTableFeatures = tableFeatures({
  rowSortingFeature,
  sortedRowModel: createSortedRowModel(),
  sortFns,
  columnMeta: metaHelper<{ align?: 'right' }>(),
})

type CatalogColumn = ColumnDef<typeof catalogTableFeatures, ContentItem, any>
const helper = createColumnHelper<typeof catalogTableFeatures, ContentItem>()

export function buildColumns(hasPlayback: boolean, refetch?: Record<string, RefetchSummary>): CatalogColumn[] {
  const base: CatalogColumn[] = [
    helper.accessor('contentType', {
      header: 'Type',
      cell: (ctx) => <TypeBadge type={ctx.getValue()} />,
      sortFn: 'text',
    }),
    helper.accessor('displayName', {
      header: 'Name',
      cell: (ctx) => {
        const item = ctx.row.original
        const releaseYear = year(item)
        return (
          <div className="flex items-center gap-2">
            <Link
              to={detailPath(item)}
              className="font-medium text-slate-100 hover:text-indigo-300 hover:underline"
            >
              {item.displayName}
            </Link>
            {releaseYear !== null && <span className="text-slate-500">({releaseYear})</span>}
          </div>
        )
      },
      sortFn: (a, b) =>
        a.original.displayName
          .toLowerCase()
          .localeCompare(b.original.displayName.toLowerCase()),
    }),
    helper.accessor('sizeOnDiskBytes', {
      header: 'Size',
      cell: (ctx) => <span className="tabular-nums">{formatBytes(ctx.getValue())}</span>,
      meta: { align: 'right' },
    }),
    helper.accessor('fileCount', {
      header: 'Files',
      cell: (ctx) => <span className="tabular-nums">{ctx.getValue().toLocaleString()}</span>,
      meta: { align: 'right' },
    }),
    helper.accessor((item) => detailCount(item) ?? -1, {
      id: 'detail',
      header: 'Seasons / Albums',
      cell: (ctx) => <span className="text-slate-400">{detailLabel(ctx.row.original)}</span>,
      meta: { align: 'right' },
    }),
    // The accessor is elapsed time, not the timestamp, so that sorting
    // descending under a header reading "Age" puts the oldest items first.
    helper.accessor(
      (item) => (item.addedAt === null ? undefined : Date.now() - new Date(item.addedAt).getTime()),
      {
        id: 'addedAt',
        header: 'Age',
        sortUndefined: 'last',
        meta: { align: 'right' },
        cell: (ctx) => {
          const { addedAt } = ctx.row.original
          if (addedAt === null) return <span className="text-slate-600">—</span>
          return (
            <span className="tabular-nums" title={absoluteTime(addedAt)}>
              {formatAge(addedAt)}
            </span>
          )
        },
      },
    ),
    helper.display({
      id: 'instances',
      header: 'Instances',
      cell: (ctx) => <InstanceChips instances={ctx.row.original.instances} />,
    }),
  ]

  const refetchColumns = refetch ? [
    scoreColumn('refetch', 'Refetch', REFETCH_HINT, (item) => refetch[rowId(item)]?.score ?? null),
  ] : []
  if (!hasPlayback) return [...base, ...refetchColumns]

  return [
    ...base,
    helper.accessor((item) => item.playback?.playCount ?? undefined, {
      id: 'plays',
      header: 'Plays',
      sortUndefined: 'last',
      meta: { align: 'right' },
      cell: (ctx) => {
        const item = ctx.row.original
        if (item.playback === null) return <span className="text-slate-600">—</span>
        if (isNeverPlayed(item)) {
          return (
            <span className="rounded bg-red-500/15 px-1.5 py-0.5 text-xs font-medium text-red-300">
              Never
            </span>
          )
        }
        return <span className="tabular-nums">{item.playback.playCount.toLocaleString()}</span>
      },
    }),
    helper.accessor((item) => item.playback?.playDurationSeconds ?? undefined, {
      id: 'watchTime',
      header: 'Watch time',
      sortUndefined: 'last',
      meta: { align: 'right' },
      cell: (ctx) => {
        const item = ctx.row.original
        if (item.playback === null) return <span className="text-slate-600">—</span>
        if (isNeverPlayed(item)) return <span className="text-red-300">Never</span>
        return (
          <span className="tabular-nums">
            {formatDuration(item.playback.playDurationSeconds)}
          </span>
        )
      },
    }),
    helper.accessor(
      (item) =>
        item.playback?.lastPlayedAt ? new Date(item.playback.lastPlayedAt).getTime() : undefined,
      {
        id: 'lastPlayed',
        header: 'Last played',
        sortUndefined: 'last',
        meta: { align: 'right' },
        cell: (ctx) => {
          const item = ctx.row.original
          if (item.playback === null) return <span className="text-slate-600">—</span>
          if (item.playback.playCount === 0) return <span className="text-red-300">Never</span>
          if (item.playback.lastPlayedAt === null) return <span className="text-slate-500">—</span>
          return (
            <span title={absoluteTime(item.playback.lastPlayedAt)}>
              {relativeTime(item.playback.lastPlayedAt)}
            </span>
          )
        },
      },
    ),
    scoreColumn('popularity', 'Popularity', POPULARITY_HINT, (item) => item.popularityScore),
    scoreColumn('reclaim', 'Reclaim', RECLAIM_HINT, (item) => item.reclaimScore),
    ...refetchColumns,
  ]
}

// A 0–100 backend score. Unknown (`null`) sorts last in both directions.
function scoreColumn(
  id: string,
  label: string,
  hint: string,
  score: (item: ContentItem) => number | null,
): CatalogColumn {
  return helper.accessor((item) => score(item) ?? undefined, {
    id,
    header: () => <span title={hint}>{label}</span>,
    sortUndefined: 'last',
    meta: { align: 'right' },
    cell: (ctx) => {
      const value = score(ctx.row.original)
      if (value === null) {
        return (
          <span className="text-slate-600" title="Not enough data to score">
            —
          </span>
        )
      }
      return <span className="tabular-nums">{value}</span>
    },
  })
}
