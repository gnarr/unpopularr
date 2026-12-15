import { ArrowDown, ArrowUp, ArrowUpDown, ChevronLeft, ChevronRight } from 'lucide-react'
import { useMemo, useRef } from 'react'
import { flexRender, useTable, type SortingState } from '@tanstack/react-table'
import type { ContentItem } from '../api/types'
import type { RefetchSummary } from '../api/refetch'
import { rowId } from '../lib/content'
import { buildColumns, catalogTableFeatures } from './columns'

export function CatalogTable({
  pageIndex,
  onPageChange,
  items,
  hasPlayback,
  refetch,
  sorting,
  onSortingChange,
}: {
  pageIndex: number
  onPageChange: (index: number) => void
  items: ContentItem[]
  hasPlayback: boolean
  refetch?: Record<string, RefetchSummary>
  sorting: SortingState
  onSortingChange: (sorting: SortingState) => void
}) {
  const columns = useMemo(() => buildColumns(hasPlayback, refetch), [hasPlayback, refetch])
  // TanStack caches accessor values on the rows until the data reference changes.
  const data = useMemo(() => refetch ? [...items] : items, [items, refetch])

  const table = useTable({
    features: catalogTableFeatures,
    data,
    columns,
    state: { sorting },
    // react-table hands us an updater (value or fn); resolve it against the
    // current sorting so the parent only ever stores a plain value.
    onSortingChange: (updater) =>
      onSortingChange(typeof updater === 'function' ? updater(sorting) : updater),
    getRowId: rowId,
    enableMultiSort: true,
  })

  const container = useRef<HTMLDivElement>(null)
  const rows = table.getRowModel().rows
  const pageSize = 50
  const lastPage = Math.ceil(rows.length / pageSize) - 1
  const page = Math.min(pageIndex, lastPage)
  const start = page * pageSize
  const headers = table.getFlatHeaders()
  const sort = sorting.find(entry => headers.some(header => header.column.id === entry.id))

  return (
    <div className="catalog" ref={container}>
      <div className="flex items-center gap-2 border-t border-slate-800 px-4 py-2 text-xs text-slate-400">
        <span className="mr-auto" role="status">{rows.length.toLocaleString()} {rows.length === 1 ? 'result' : 'results'}</span>
        Sort by
        <select className="cursor-pointer max-w-24 bg-slate-900 p-1 sm:max-w-none font-medium text-slate-200" aria-label="Sort by"
          value={sort?.id ?? ''}
          onChange={event => onSortingChange(event.target.value ? [{ id: event.target.value, desc: event.target.value !== 'displayName' }] : [])}>
          <option value="">Default</option>
          {headers.filter(header => header.column.getCanSort()).map(header => (
            <option key={header.id} value={header.column.id}>{label(header.column.id, header.column.columnDef.header)}</option>
          ))}
        </select>
        {sort && <button aria-label={sort.desc ? 'Sort ascending' : 'Sort descending'} className="rounded p-1 text-indigo-300 hover:bg-slate-800"
          onClick={() => onSortingChange([{ ...sort, desc: !sort.desc }])}>
          {sort.desc ? <ArrowDown size={16} /> : <ArrowUp size={16} />}
        </button>}
      </div>
      <table className="w-full border-separate border-spacing-0 text-sm">
        <thead className="sticky top-16 z-10 bg-slate-800">
          {table.getHeaderGroups().map((group) => (
            <tr key={group.id}>
              {group.headers.filter(header => visible(header.column.id)).map((header) => {
                const align = header.column.columnDef.meta?.align
                const sorted = header.column.getIsSorted()
                const canSort = header.column.getCanSort()
                return (
                  <th
                    key={header.id}
                    aria-sort={
                      !canSort
                        ? undefined
                        : sorted === 'asc'
                          ? 'ascending'
                          : sorted === 'desc'
                            ? 'descending'
                            : 'none'
                    }
                    className={`select-none border-b border-slate-800 px-3 py-3 text-xs font-medium text-slate-400 ${
                      align === 'right' ? 'text-right' : 'text-left'
                    }`}
                  >
                    <button
                      type="button"
                      disabled={!canSort}
                      onClick={canSort ? header.column.getToggleSortingHandler() : undefined}
                      className={`inline-flex items-center gap-1 rounded ${
                        canSort
                          ? 'cursor-pointer hover:text-slate-200 focus:outline-none focus-visible:ring-1 focus-visible:ring-indigo-400'
                          : ''
                      }`}
                    >
                      {flexRender(header.column.columnDef.header, header.getContext())}
                      {sorted === 'asc' ? <ArrowUp size={14} /> : sorted === 'desc' ? <ArrowDown size={14} /> : <ArrowUpDown size={12} className="opacity-50" />}
                    </button>
                  </th>
                )
              })}
            </tr>
          ))}
        </thead>
        <tbody>
          {rows.slice(start, start + pageSize).map((row) => {
            return (
              <tr key={row.id} className="hover:bg-slate-800/50">
                {row.getAllCells().filter(cell => visible(cell.column.id)).map((cell) => {
                  const align = cell.column.columnDef.meta?.align
                  return (
                    <td
                      key={cell.id}
                      data-column={cell.column.id}
                      data-label={label(cell.column.id, cell.column.columnDef.header)}
                      className={`border-b border-slate-800/60 px-3 py-3 ${align === 'right' ? 'text-right' : 'text-left'}`}
                    >
                      {flexRender(cell.column.columnDef.cell, cell.getContext())}
                    </td>
                  )
                })}
              </tr>
            )
          })}
        </tbody>
      </table>
      {lastPage > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-2 p-3 text-xs sm:text-sm text-slate-400">
          <span>{start + 1}–{Math.min(start + pageSize, rows.length)} of {rows.length.toLocaleString()}</span>
          <div className="flex gap-2">
            <button className="control" disabled={!page} onClick={() => changePage(page - 1)}><ChevronLeft size={16} /> Previous</button>
            <button className="control" disabled={page === lastPage} onClick={() => changePage(page + 1)}>Next <ChevronRight size={16} /></button>
          </div>
        </div>
      )}
    </div>
  )

  function changePage(index: number) {
    onPageChange(index)
    container.current?.scrollIntoView()
  }
}

function visible(id: string) {
  return !['contentType', 'detail'].includes(id)
}

function label(id: string, header: unknown) {
  return typeof header === 'string' ? header : id.charAt(0).toUpperCase() + id.slice(1)
}
