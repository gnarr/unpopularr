import type { ContentItem } from '../api/types'

export function stableId(item: ContentItem): string {
  switch (item.contentType) {
    case 'movie':
      return String(item.tmdbId)
    case 'series':
      return String(item.tvdbId)
    case 'artist':
      return item.musicBrainzId
  }
}

export function rowId(item: ContentItem): string {
  return `${item.contentType}:${stableId(item)}`
}

export function detailPath(item: ContentItem): string {
  switch (item.contentType) {
    case 'movie':
      return `/movies/${item.tmdbId}`
    case 'series':
      return `/series/${item.tvdbId}`
    case 'artist':
      return `/artists/${encodeURIComponent(item.musicBrainzId)}`
  }
}

export function year(item: ContentItem): number | null {
  return item.contentType === 'artist' ? null : item.year
}

// Sortable count of the type-specific child unit; movies have none.
export function detailCount(item: ContentItem): number | null {
  switch (item.contentType) {
    case 'series':
      return item.seasonsWithFiles
    case 'artist':
      return item.albumsWithFiles
    case 'movie':
      return null
  }
}

export function detailLabel(item: ContentItem): string {
  switch (item.contentType) {
    case 'series':
      return `${item.seasonsWithFiles} ${item.seasonsWithFiles === 1 ? 'season' : 'seasons'}`
    case 'artist':
      return `${item.albumsWithFiles} ${item.albumsWithFiles === 1 ? 'album' : 'albums'}`
    case 'movie':
      return '—'
  }
}

// True only when playback data exists AND the item was never played. A `null`
// playback (unavailable) is NOT never-played — the distinction is load-bearing.
export function isNeverPlayed(item: ContentItem): boolean {
  return item.playback !== null && item.playback.playCount === 0
}

// Tooltip shared by the catalog column and the detail stat card. Mirrors the
// README's "Popularity score" section; the backend computes the score.
export const POPULARITY_HINT =
  'How much this is used, 0–100. Each day with playback counts once, and its weight ' +
  'halves every 180 days. Watch time, size and age are ignored. 0 means no recorded ' +
  'playback lately, not proof that nobody watched.'

// Mirrors the README's "Reclaim score" section.
export const RECLAIM_HINT =
  'How attractive this is to remove to reclaim disk space, 0–100. High scores mean it is ' +
  'large, old, idle and unpopular. Recently played or newly added media is protected. ' +
  'When Refetch is enabled, a score of 0 keeps 20% of the base Reclaim score, ' +
  '100 keeps 100%, and unknown keeps 75%.'

export function playbackAvailable(items: ContentItem[]): boolean {
  return items.some((item) => item.playback !== null)
}
