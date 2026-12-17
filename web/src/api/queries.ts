import { useMemo } from 'react'
import { useQuery } from '@tanstack/react-query'
import {
  PLAYBACK_NOT_CONFIGURED,
  getArtist,
  getContent,
  getInstances,
  getMovie,
  getPlaybackSyncStatus,
  getSeries,
  getSyncStatus,
} from './client'
import { ApiError, request } from './http'
import { queryKeys } from './queryKeys'
import type { InstanceLink } from './types'

const POLL_INTERVAL_MS = 2000

interface StorageReport {
  capacity: { totalBytes: number; availableBytes: number; partial: boolean; estimated: boolean }
  refreshAfterMs: number
}

export function useStorage() {
  return useQuery({
    queryKey: queryKeys.storage,
    queryFn: () => request<StorageReport>('/api/v1/storage'),
    networkMode: 'online',
    staleTime: 0,
    refetchOnWindowFocus: true,
    refetchInterval: query => query.state.status === 'error'
      ? 60_000
      : query.state.data?.refreshAfterMs ?? false,
  })
}

export function useContent() {
  return useQuery({
    queryKey: queryKeys.content,
    queryFn: getContent,
    staleTime: 60_000,
  })
}

export function useInstances() {
  return useQuery({
    queryKey: queryKeys.instances,
    queryFn: getInstances,
    // Instance config is static for a process; refetch rarely.
    staleTime: Infinity,
  })
}

// Instance deep-link metadata keyed by instance id, for O(1) lookup while
// rendering per-item instance labels. Empty until the query resolves, so
// callers naturally render plain labels (no link) in the meantime.
export function useInstanceMap(): Map<string, InstanceLink> {
  const { data } = useInstances()
  return useMemo(() => new Map((data ?? []).map((link) => [link.id, link])), [data])
}

export function useSeries(tvdbId: number) {
  return useQuery({
    queryKey: queryKeys.series(tvdbId),
    queryFn: () => getSeries(tvdbId),
    staleTime: 60_000,
    enabled: Number.isFinite(tvdbId),
    retry: retryExceptNotFound,
  })
}

export function useMovie(tmdbId: number) {
  return useQuery({
    queryKey: queryKeys.movie(tmdbId),
    queryFn: () => getMovie(tmdbId),
    staleTime: 60_000,
    enabled: Number.isFinite(tmdbId),
    retry: retryExceptNotFound,
  })
}

export function useArtist(musicBrainzId: string) {
  return useQuery({
    queryKey: queryKeys.artist(musicBrainzId),
    queryFn: () => getArtist(musicBrainzId),
    staleTime: 60_000,
    enabled: musicBrainzId.length > 0,
    retry: retryExceptNotFound,
  })
}

// A 404 is a definitive "no such item" — don't burn the default retry on it.
function retryExceptNotFound(failureCount: number, error: Error) {
  return navigator.onLine && failureCount < 1 && !(error instanceof ApiError && error.status === 404)
}

export function useSyncStatus() {
  return useQuery({
    queryKey: queryKeys.sync,
    queryFn: getSyncStatus,
    networkMode: 'online',
    // Poll only while a sync is running; stop on any terminal status.
    refetchInterval: (query) =>
      query.state.data?.status === 'running' ? POLL_INTERVAL_MS : false,
    refetchOnWindowFocus: true,
  })
}

export function usePlaybackSyncStatus() {
  return useQuery({
    queryKey: queryKeys.playbackSync,
    queryFn: getPlaybackSyncStatus,
    networkMode: 'online',
    retry: false,
    refetchInterval: (query) => {
      const data = query.state.data
      const running =
        data != null && data !== PLAYBACK_NOT_CONFIGURED && data.status === 'running'
      return running ? POLL_INTERVAL_MS : false
    },
    refetchOnWindowFocus: true,
  })
}
