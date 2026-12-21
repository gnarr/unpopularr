export const queryKeys = {
  storage: ['storage'] as const,
  content: ['content'] as const,
  instances: ['instances'] as const,
  // The `*All` keys are prefixes that invalidate every cached detail at once.
  seriesAll: ['series'] as const,
  series: (tvdbId: number) => ['series', tvdbId] as const,
  movieAll: ['movie'] as const,
  movie: (tmdbId: number) => ['movie', tmdbId] as const,
  artistAll: ['artist'] as const,
  artist: (musicBrainzId: string) => ['artist', musicBrainzId.toLowerCase()] as const,
  sync: ['sync'] as const,
  playbackSync: ['playbackSync'] as const,
}
