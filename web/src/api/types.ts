// Mirrors the backend's serde JSON contract (camelCase). ISO timestamps are kept
// as strings and parsed only at the formatting boundary.

export interface InstanceReference {
  id: string
  name: string
  lastSuccessfulSyncAt: string
  // Path into this instance's *arr web UI for the item this reference belongs
  // to (e.g. `movie/inception-27205`), relative to the instance's external
  // URL. `null` when the routing slug isn't available yet (pre-slug snapshot).
  deepLinkPath: string | null
}

export interface PlaybackMetrics {
  playCount: number
  playDurationSeconds: number
  lastPlayedAt: string | null
}

// One calendar day of movie playback (UTC) — the finest grain the backend
// returns. The chart re-buckets these to the resolution the user picks. Only
// days that had playback are present; the chart fills the gaps.
export interface DailyPlayback {
  // `YYYY-MM-DD` (UTC).
  date: string
  playCount: number
  playDurationSeconds: number
}

// One watching user's playback of an item, most plays first. Plays the backend
// can't attribute to a user are reported via `unknownUserPlayCount` instead.
export interface UserPlayback {
  // Older offline responses predate support for multiple sources.
  sourceId?: string
  userId: number | string
  // Display name from the user's most recent session; null when the source
  // never reported one.
  userName: string | null
  playback: PlaybackMetrics
}

interface ContentBase {
  displayName: string
  sizeOnDiskBytes: number
  fileCount: number
  instances: InstanceReference[]
  // Oldest acquisition date across instances — when this first landed in the
  // library. `null` until a re-sync populates it, or when nothing reports one.
  addedAt: string | null
  // `null` means playback is unavailable (no provider configured, or no sync yet).
  // When available, never-played content has playCount 0 and lastPlayedAt null.
  playback: PlaybackMetrics | null
  // Recency-weighted 0–100 score of the days with playback. `null` when
  // playback is unavailable (as with `playback`); 0 means none recorded lately.
  popularityScore: number | null
  // 0–100: how attractive this is to delete to reclaim disk space. `null` when
  // playback is unavailable, `addedAt` is unknown, or plays have no date.
  reclaimScore: number | null
}

export interface MovieItem extends ContentBase {
  contentType: 'movie'
  tmdbId: number
  year: number
}

export interface SeriesItem extends ContentBase {
  contentType: 'series'
  tvdbId: number
  year: number
  seasonsWithFiles: number
}

export interface ArtistItem extends ContentBase {
  contentType: 'artist'
  musicBrainzId: string
  albumsWithFiles: number
}

export type ContentItem = MovieItem | SeriesItem | ArtistItem
export type ContentType = ContentItem['contentType']

// Per-series detail (GET /api/v1/series/{tvdbId}). Mirrors the backend
// `SeriesDetails` serde struct; the season/instance breakdowns are data the flat
// catalog list discards.
export interface SeriesEpisodeDetail {
  episodeNumber: number
  title: string
  airDateUtc: string | null
  hasFile: boolean
  sizeOnDiskBytes: number
  // When this episode's file was acquired, earliest across instances.
  addedAt: string | null
  playback: PlaybackMetrics | null
}

export interface SeriesSeasonDetail {
  seasonNumber: number
  fileCount: number
  // Distinct episodes known to Sonarr, aired or not. 0 when the snapshot
  // predates episode collection (run a sync to populate).
  episodeCount: number
  episodesWithFiles: number
  sizeOnDiskBytes: number
  playback: PlaybackMetrics | null
  episodes: SeriesEpisodeDetail[]
}

export interface SeriesInstanceDetail {
  instance: InstanceReference
  sizeOnDiskBytes: number
  fileCount: number
  seasonNumbers: number[]
}

export interface SeriesDetails {
  displayName: string
  tvdbId: number
  year: number
  sizeOnDiskBytes: number
  fileCount: number
  instances: InstanceReference[]
  // Oldest acquisition date across instances — the age of the oldest episode
  // file, or of the series itself when no episode reports one.
  addedAt: string | null
  seasons: SeriesSeasonDetail[]
  instanceDetails: SeriesInstanceDetail[]
  playback: PlaybackMetrics | null
  // Recency-weighted 0–100 score of the days with playback. `null` when
  // playback is unavailable (as with `playback`); 0 means none recorded lately.
  popularityScore: number | null
  // 0–100: how attractive this is to delete to reclaim disk space. `null` when
  // playback is unavailable, `addedAt` is unknown, or plays have no date.
  reclaimScore: number | null
  // Series-level plays with no episode cell to land on (legacy aggregates,
  // events without positions, specials). Null when playback is unavailable.
  unattributedPlayCount: number | null
  // Per-user playback, most plays first. Empty when playback is unavailable.
  userPlayback: UserPlayback[]
  // Plays not attributable to a user (legacy aggregates, events synced before
  // user tracking). Null when playback is unavailable.
  unknownUserPlayCount: number | null
}

// Per-movie detail (GET /api/v1/movies/{tmdbId}). Mirrors the backend
// `MovieDetails` serde struct.
export interface MovieInstanceDetail {
  instance: InstanceReference
  sizeOnDiskBytes: number
  fileCount: number
}

export interface MovieDetails {
  displayName: string
  tmdbId: number
  year: number
  sizeOnDiskBytes: number
  fileCount: number
  instances: InstanceReference[]
  instanceDetails: MovieInstanceDetail[]
  playback: PlaybackMetrics | null
  // Recency-weighted 0–100 score of the days with playback. `null` when
  // playback is unavailable (as with `playback`); 0 means none recorded lately.
  popularityScore: number | null
  // 0–100: how attractive this is to delete to reclaim disk space. `null` when
  // playback is unavailable, `addedAt` is unknown, or plays have no date.
  reclaimScore: number | null
  // Oldest acquisition date across instances, and the plot's left edge.
  // `null` until a re-sync populates it (fall back to the first played day).
  addedAt: string | null
  // Per-day playback totals, ascending by day.
  dailyPlayback: DailyPlayback[]
  // Per-user playback, most plays first. Empty when playback is unavailable.
  userPlayback: UserPlayback[]
  // Plays not attributable to a user (legacy aggregates, events synced before
  // user tracking). Null when playback is unavailable.
  unknownUserPlayCount: number | null
}

// Per-artist detail (GET /api/v1/artists/{musicBrainzId}). Mirrors the backend
// `ArtistDetails` serde struct. Artists have no year — Lidarr doesn't model one.
export interface ArtistAlbumDetail {
  musicBrainzId: string
  // '' for snapshots synced before the title column existed; the next Lidarr
  // sync fills it.
  title: string
  sizeOnDiskBytes: number
  fileCount: number
}

export interface ArtistInstanceDetail {
  instance: InstanceReference
  sizeOnDiskBytes: number
  fileCount: number
  albumCount: number
}

export interface ArtistDetails {
  displayName: string
  musicBrainzId: string
  sizeOnDiskBytes: number
  fileCount: number
  instances: InstanceReference[]
  // Oldest acquisition date across instances — the age of the oldest album, or
  // of the artist itself when no album reports one.
  addedAt: string | null
  albums: ArtistAlbumDetail[]
  instanceDetails: ArtistInstanceDetail[]
  playback: PlaybackMetrics | null
  // Recency-weighted 0–100 score of the days with playback. `null` when
  // playback is unavailable (as with `playback`); 0 means none recorded lately.
  popularityScore: number | null
  // 0–100: how attractive this is to delete to reclaim disk space. `null` when
  // playback is unavailable, `addedAt` is unknown, or plays have no date.
  reclaimScore: number | null
  // Per-user playback, most plays first. Empty when playback is unavailable.
  userPlayback: UserPlayback[]
  // Plays not attributable to a user (legacy aggregates, events synced before
  // user tracking). Null when playback is unavailable.
  unknownUserPlayCount: number | null
}

// Browser-facing instance metadata (GET /api/v1/instances). `externalUrl` is
// the configured external_url or, when unset, the API base_url — always with a
// trailing slash so it can be a base for URL joins. Deliberately excludes the
// API key.
export interface InstanceLink {
  allowContentDeletion?: boolean
  allowSeasonDeletion?: boolean
  id: string
  kind: InstanceKind
  externalUrl: string
}

export type SyncTrigger = 'startup' | 'scheduled' | 'manual'
export type SyncStatus = 'running' | 'succeeded' | 'partial' | 'failed'
export type InstanceKind = 'sonarr' | 'radarr' | 'lidarr'

export interface InstanceSyncResult {
  id: string
  name: string
  kind: InstanceKind
  status: SyncStatus
  importedItems: number
  error: string | null
  startedAt: string
  completedAt: string | null
}

export interface SyncRun {
  id: number
  trigger: SyncTrigger
  status: SyncStatus
  startedAt: string
  completedAt: string | null
  importedItems: number
  instances: InstanceSyncResult[]
}

export interface PlaybackSyncRun {
  sources?: PlaybackSyncRun[]
  id: number
  sourceId: string
  trigger: SyncTrigger
  status: SyncStatus
  startedAt: string
  completedAt: string | null
  matchedHistoryRows: number
  unmatchedHistoryRows: number
  error: string | null
}
