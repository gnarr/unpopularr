import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { useTable, type SortingState } from '@tanstack/react-table'
import type { MovieItem } from '../api/types'
import { rowId } from '../lib/content'
import { buildColumns, catalogTableFeatures } from './columns'

type Scores = Pick<MovieItem, 'popularityScore' | 'reclaimScore'>

function movie(tmdbId: number, scores: Partial<Scores>): MovieItem {
  return {
    contentType: 'movie',
    displayName: `Movie ${tmdbId}`,
    sizeOnDiskBytes: 100,
    fileCount: 1,
    instances: [],
    addedAt: null,
    playback: { playCount: 0, playDurationSeconds: 0, lastPlayedAt: null },
    popularityScore: null,
    reclaimScore: null,
    tmdbId,
    year: 2020,
    ...scores,
  }
}

// Exercise the catalog's column definitions and sorted row model through the React adapter.
function sortedScores(
  items: MovieItem[],
  sorting: SortingState,
  score: keyof Scores,
): Array<number | null> {
  function SortedScores() {
    const table = useTable({
      features: catalogTableFeatures,
      data: items,
      columns: buildColumns(true),
      state: { sorting },
    })
    return JSON.stringify(table.getRowModel().rows.map((row) => row.original[score]))
  }

  return JSON.parse(renderToStaticMarkup(createElement(SortedScores)))
}

const columnIds = (hasPlayback: boolean) => buildColumns(hasPlayback).map((column) => column.id)

describe('popularity column', () => {
  const items = [40, null, 0, 90].map((popularityScore, id) => movie(id, { popularityScore }))
  const sorted = (desc: boolean) =>
    sortedScores(items, [{ id: 'popularity', desc }], 'popularityScore')

  it('sorts ascending with unavailable scores last', () => {
    expect(sorted(false)).toEqual([0, 40, 90, null])
  })

  it('sorts descending with unavailable scores still last', () => {
    expect(sorted(true)).toEqual([90, 40, 0, null])
  })

  it('only exists when playback data is available', () => {
    expect(columnIds(true)).toContain('popularity')
    expect(columnIds(false)).not.toContain('popularity')
  })
})

describe('reclaim column', () => {
  const items = [12, null, 85, 0, null].map((reclaimScore, id) => movie(id, { reclaimScore }))
  const sorted = (desc: boolean) => sortedScores(items, [{ id: 'reclaim', desc }], 'reclaimScore')

  it('sorts ascending with unavailable scores last', () => {
    expect(sorted(false)).toEqual([0, 12, 85, null, null])
  })

  it('sorts descending with unavailable scores still last', () => {
    expect(sorted(true)).toEqual([85, 12, 0, null, null])
  })

  it('only exists when playback data is available', () => {
    expect(columnIds(true)).toContain('reclaim')
    expect(columnIds(false)).not.toContain('reclaim')
  })
})

describe('refetch column', () => {
  const items = [movie(1, {}), movie(2, {}), movie(3, {})]
  const refetch = {
    'movie:1': { score: 0, scoredAt: null, covered: 1, total: 1, failures: 0 },
    'movie:3': { score: 69, scoredAt: null, covered: 1, total: 1, failures: 0 },
  }

  it('comes after Reclaim and is available without playback', () => {
    expect(buildColumns(true, refetch).map((column) => column.id).slice(-2)).toEqual(['reclaim', 'refetch'])
    expect(buildColumns(false, refetch).at(-1)?.id).toBe('refetch')
    expect(columnIds(true)).not.toContain('refetch')
  })

  it('sorts zero as a score and puts unrated items last in both directions', () => {
    function Rows({ desc }: { desc: boolean }) {
      const table = useTable({
        features: catalogTableFeatures,
        data: items,
        columns: buildColumns(false, refetch),
        state: { sorting: [{ id: 'refetch', desc }] },
      })
      return table.getRowModel().rows.map((row) => rowId(row.original)).join(',')
    }

    expect(renderToStaticMarkup(createElement(Rows, { desc: false }))).toBe('movie:1,movie:3,movie:2')
    expect(renderToStaticMarkup(createElement(Rows, { desc: true }))).toBe('movie:3,movie:1,movie:2')
  })
})
