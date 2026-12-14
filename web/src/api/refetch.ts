import { useQuery } from '@tanstack/react-query'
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

interface RefetchDetails {
  summary: RefetchSummary
  children: Record<string, RefetchChild>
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

export function useRefetchOverview() {
  return useQuery({
    queryKey: ['refetch', 'overview'],
    queryFn: () => request<{ items: Record<string, RefetchSummary> }>('/api/v1/refetch'),
    refetchInterval: (query) => query.state.data ? SCORE_POLL_INTERVAL : false,
  })
}

export function useRefetchDetails(kind: ContentType, id: number | string) {
  return useQuery({
    queryKey: ['refetch', kind, id],
    queryFn: () => request<RefetchDetails>(`/api/v1/refetch/${kind}/${encodeURIComponent(id)}`),
    refetchInterval: (query) => query.state.data ? SCORE_POLL_INTERVAL : false,
  })
}

export function useRefetchActivity() {
  return useQuery({
    queryKey: ['refetch', 'activity'],
    queryFn: () => request<RefetchActivity>('/api/v1/refetch/activity'),
    refetchInterval: (query) => query.state.data ? 5_000 : false,
  })
}
