import { useLayoutEffect, useMemo, type RefObject } from 'react'
import { Link, useNavigate } from 'react-router'
import { RefreshCw } from 'lucide-react'
import { useOnline } from '../lib/useOnline'
import { relativeTime, absoluteTime } from '../lib/format'
import { useContent, useInstances, useSyncStatus } from '../api/queries'
import { useRefetchOverview } from '../api/refetch'
import type { ContentType } from '../api/types'
import { playbackAvailable } from '../lib/content'
import { matchesFilters, type CatalogFilters } from '../lib/filters'
import { Button } from '../components/Button'
import { EmptyState } from '../components/EmptyState'
import { StatCardSkeleton, TableSkeleton } from '../components/Skeletons'
import { CatalogStats } from './CatalogStats'
import { CatalogTable } from './CatalogTable'
import { CatalogToolbar } from './CatalogToolbar'
import { useCatalogSettings } from './catalogSettings'

export function CatalogView({ scrollPosition }: { scrollPosition: RefObject<number> }) {
  const navigate = useNavigate()
  const content = useContent()
  const online = useOnline()
  const { data: sync } = useSyncStatus()
  const refetch = useRefetchOverview()
  const [settings, update, resetFilters] = useCatalogSettings()

  useLayoutEffect(() => {
    // Loading placeholders can clamp scrollY before the next page is ready.
    if (!content.isSuccess) return
    window.scrollTo(0, scrollPosition.current)
    function rememberScroll() {
      scrollPosition.current = window.scrollY
    }
    window.addEventListener('scroll', rememberScroll)
    return () => window.removeEventListener('scroll', rememberScroll)
  }, [content.isSuccess, scrollPosition])

  const items = useMemo(() => content.data ?? [], [content.data])
  const { data: configured } = useInstances()
  const hasPlayback = useMemo(() => playbackAvailable(items), [items])

  const types = useMemo(() => new Set<ContentType>(settings.types), [settings.types])
  const instanceIds = useMemo(() => new Set(settings.instanceIds), [settings.instanceIds])

  const filtered = useMemo(() => {
    const filters: CatalogFilters = {
      search: settings.search,
      types,
      instanceIds,
      neverPlayedOnly: hasPlayback && settings.neverPlayedOnly,
    }
    return items.filter((item) => matchesFilters(item, filters))
  }, [items, hasPlayback, settings.search, types, instanceIds, settings.neverPlayedOnly])

  if (content.isPending) {
    return (
      <div className="space-y-6">
        <div className="grid grid-cols-2 gap-4 sm:grid-cols-4">
          {Array.from({ length: 4 }).map((_, index) => (
            <StatCardSkeleton key={index} />
          ))}
        </div>
        <TableSkeleton />
      </div>
    )
  }

  if (content.isError) {
    return (
      <EmptyState
        title="Couldn't load the catalog"
        description={content.error instanceof Error ? content.error.message : 'Unknown error'}
        action={<Button onClick={() => content.refetch()}>Retry</Button>}
      />
    )
  }

  if (!items.length && configured?.length === 0) {
    return (
      <EmptyState title="Connect your library"
        description="Add Sonarr, Radarr or Lidarr in Settings to start importing media."
        action={<Button onClick={() => navigate('/settings')}>Open Settings</Button>} />
    )
  }

  if (items.length === 0) {
    return (
      <EmptyState
        title="No content imported yet"
        description="Run a library sync to import your Sonarr, Radarr, and Lidarr content."
        action={<Button onClick={() => navigate('/activity')}>Go to Activity</Button>}
      />
    )
  }

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="page-title">Catalog <span className="ml-2 text-base font-medium tracking-normal text-slate-400">{items.length.toLocaleString()} items</span></h1>
        {online && <Link to="/activity" className="flex items-center gap-2 text-xs text-slate-400 hover:text-indigo-300 sm:text-sm" title={sync?.completedAt ? absoluteTime(sync.completedAt) : undefined}>
          <RefreshCw size={14} className={sync?.status === 'running' ? 'animate-spin' : ''} />
          {sync?.status === 'running' ? 'Syncing…' : sync?.completedAt ? `Last sync ${relativeTime(sync.completedAt)}` : 'Sync library'}
        </Link>}
      </div>
      <CatalogStats items={items} hasPlayback={hasPlayback} />
      <section className="panel">
        <CatalogToolbar
          onClear={resetFilters}
          items={items}
          search={settings.search}
          onSearch={(value) => update({ search: value })}
          types={types}
          onTypes={(value) => update({ types: [...value] })}
          instanceIds={instanceIds}
          onInstanceIds={(value) => update({ instanceIds: [...value] })}
          neverPlayedOnly={settings.neverPlayedOnly}
          onNeverPlayedOnly={(value) => update({ neverPlayedOnly: value })}
          hasPlayback={hasPlayback}
          showRefetch={refetch.data ? settings.showRefetch : undefined}
          onShowRefetch={(showRefetch) => update({ showRefetch })}
        />
        {filtered.length === 0 ? (
          <EmptyState
            title="No items match your filters"
            action={<Button onClick={resetFilters}>Clear filters</Button>}
          />
        ) : (
          <CatalogTable
            pageIndex={settings.pageIndex ?? 0}
            onPageChange={(pageIndex) => update({ pageIndex })}
            items={filtered}
            hasPlayback={hasPlayback}
            refetch={settings.showRefetch ? refetch.data?.items : undefined}
            sorting={settings.sorting}
            onSortingChange={(sorting) => update({ sorting })}
          />
        )}
      </section>
    </div>
  )
}
