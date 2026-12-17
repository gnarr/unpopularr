import { useEffect, useRef } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { queryKeys } from './queryKeys'
import { request } from './http'
import type { ContentType } from './types'

export interface RefetchSummary {
  score: number | null
  scoredAt: string | null
  covered: number
  total: number
  failures: number
}

interface SourceEvidence {
  source: 'private' | 'semiPrivate' | 'public' | 'unknown' | 'usenet'
  indexer: string
  seeders: number | null
  contribution: number
}

export interface RefetchChild {
  summary: RefetchSummary
  samples: {
    episode: number | null
    instanceId: string
    score: number
    scoredAt: string
    evidence: SourceEvidence[]
  }[]
  failure: { message: string; failedAt: string; retryAt: string } | null
}

export interface RefetchDetails {
  summary: RefetchSummary
  children: Record<string, RefetchChild>
  queued: number
}

interface RefetchActivity {
  currentTarget: string | null
  completedSearches: number
  rated: number
  unrated: number
  failures: number
  oldestScoreAt: string | null
  nextSearchAt: string | null
}

const SCORE_POLL_INTERVAL = 30_000

function detailsKey(kind: ContentType, id: number | string) {
  return ['refetch', kind, id] as const
}

function detailsPath(kind: ContentType, id: number | string) {
  return `/api/v1/refetch/${kind}/${encodeURIComponent(id)}`
}

// Refetch polls independently of the cached catalog and detail responses.
function useRefreshReclaim(value: unknown, kind?: ContentType, id?: number | string) {
  const client = useQueryClient()
  const previous = useRef(value)
  useEffect(() => {
    const changed = previous.current !== undefined && previous.current !== value
    previous.current = value
    if (!changed) return
    void client.invalidateQueries({ queryKey: queryKeys.content })
    if (kind) void client.invalidateQueries({ queryKey: [kind, id] })
  }, [client, value, kind, id])
}

export function useRefetchOverview() {
  const overview = useQuery({
    queryKey: ['refetch', 'overview'],
    queryFn: () => request<{ items: Record<string, RefetchSummary> }>('/api/v1/refetch'),
    refetchInterval: (query) => query.state.data ? SCORE_POLL_INTERVAL : false,
  })
  useRefreshReclaim(overview.data?.items)
  return overview
}

export function useRefetchDetails(kind: ContentType, id: number | string) {
  const details = useQuery({
    queryKey: detailsKey(kind, id),
    queryFn: () => request<RefetchDetails>(detailsPath(kind, id)),
    refetchInterval: (query) => {
      const details = query.state.data
      return details ? (details.queued > 0 ? 5_000 : SCORE_POLL_INTERVAL) : false
    },
  })
  useRefreshReclaim(details.data?.summary.score, kind, id)
  return details
}

export function useQueueRefetch(kind: ContentType, id: number | string) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationKey: ['queue', ...detailsKey(kind, id)],
    mutationFn: () => request<{ queued: number }>(detailsPath(kind, id), { method: 'POST' }),
    onSuccess: (result) => {
      const queryKey = detailsKey(kind, id)
      if (result) {
        queryClient.setQueryData<RefetchDetails>(queryKey, (details) =>
          details && { ...details, queued: result.queued },
        )
      }
      return queryClient.invalidateQueries({ queryKey })
    },
  })
}

export function useRefetchActivity() {
  return useQuery({
    queryKey: ['refetch', 'activity'],
    queryFn: () => request<RefetchActivity>('/api/v1/refetch/activity'),
    refetchInterval: (query) => query.state.data ? 5_000 : false,
  })
}
