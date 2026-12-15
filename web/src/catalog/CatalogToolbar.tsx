import { useEffect, useMemo, useRef } from 'react'
import { ChevronDown, Search, Server, X } from 'lucide-react'
import type { ContentItem, ContentType } from '../api/types'
import { mediaTypes } from '../components/TypeBadge'
import { ALL_TYPES } from './catalogSettings'

interface Props {
  onClear: () => void
  items: ContentItem[]
  search: string
  onSearch: (value: string) => void
  types: Set<ContentType>
  onTypes: (value: Set<ContentType>) => void
  instanceIds: Set<string>
  onInstanceIds: (value: Set<string>) => void
  neverPlayedOnly: boolean
  onNeverPlayedOnly: (value: boolean) => void
  hasPlayback: boolean
  showRefetch: boolean | undefined
  onShowRefetch: (value: boolean) => void
}

export function CatalogToolbar(props: Props) {
  const instances = useMemo(() => {
    const byId = new Map<string, string>()
    for (const item of props.items) {
      for (const instance of item.instances) byId.set(instance.id, instance.name)
    }
    return [...byId.entries()]
      .map(([id, name]) => ({ id, name }))
      .sort((a, b) => a.name.localeCompare(b.name))
  }, [props.items])

  const menu = useRef<HTMLDetailsElement>(null)
  useEffect(() => {
    function dismiss(event: PointerEvent) {
      if (menu.current && !menu.current.contains(event.target as Node)) menu.current.open = false
    }
    document.addEventListener('pointerdown', dismiss)
    return () => document.removeEventListener('pointerdown', dismiss)
  }, [])

  const all = props.types.size === ALL_TYPES.length
  const filtered = !all || props.instanceIds.size > 0 || props.search || props.neverPlayedOnly

  return (
    <div className="space-y-3 p-3 sm:p-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex gap-1" role="group" aria-label="Media type">
          <button className="filter" aria-pressed={all} onClick={() => props.onTypes(new Set(ALL_TYPES))}>All</button>
          {ALL_TYPES.map(type => {
            const { icon: Icon, plural } = mediaTypes[type]
            const active = !all && props.types.has(type)
            return (
              <button key={type} className="filter" aria-pressed={active}
                onClick={() => {
                  const next = all ? new Set([type]) : toggle(props.types, type)
                  props.onTypes(next.size ? next : new Set(ALL_TYPES))
                }}>
                <Icon size={15} className="hidden sm:block" /> {plural}
              </button>
            )
          })}
        </div>
        <label className="control w-full sm:w-72">
          <Search size={17} className="shrink-0 text-slate-400" />
          <input type="search" value={props.search} aria-label="Search catalog"
            onChange={event => props.onSearch(event.target.value)}
            placeholder="Search catalog…" className="w-full min-w-0 bg-transparent outline-none placeholder:text-slate-500" />
        </label>
      </div>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 sm:gap-x-5 text-[13px] text-slate-300">
        {instances.length > 1 && (
          <details ref={menu} className="relative"
            onKeyDown={event => {
              if (event.key === 'Escape') {
                event.currentTarget.open = false
                event.currentTarget.querySelector('summary')?.focus()
              }
            }}
            onBlur={event => {
              if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) event.currentTarget.open = false
            }}>
            <summary className="control cursor-pointer list-none">
              <Server size={15} /> {props.instanceIds.size ? `Instances (${props.instanceIds.size})` : 'All instances'} <ChevronDown size={14} />
            </summary>
            <div className="panel absolute top-full z-15 mt-1 max-h-64 w-56 overflow-auto p-2 [overflow-wrap:anywhere] shadow-xl">
              <button className="w-full p-2 text-left text-indigo-300" onClick={() => props.onInstanceIds(new Set())}>All instances</button>
              {instances.map(instance => (
                <label key={instance.id} className="flex cursor-pointer items-center gap-2 rounded-md p-2 hover:bg-slate-800">
                  <input type="checkbox" checked={props.instanceIds.has(instance.id)}
                    onChange={() => props.onInstanceIds(toggle(props.instanceIds, instance.id))} />
                  {instance.name}
                </label>
              ))}
            </div>
          </details>
        )}
        {props.hasPlayback && (
          <label className="option">
            <input type="checkbox" checked={props.neverPlayedOnly} onChange={event => props.onNeverPlayedOnly(event.target.checked)} />
            Never played only
          </label>
        )}
        {props.showRefetch !== undefined && (
          <label className="option">
            <input type="checkbox" checked={props.showRefetch} onChange={event => props.onShowRefetch(event.target.checked)} />
            Show Refetch
          </label>
        )}
        {filtered && <button className="flex items-center gap-1 text-indigo-300" onClick={props.onClear}><X size={14} /> Reset</button>}
      </div>
    </div>
  )
}

function toggle<T>(set: Set<T>, value: T): Set<T> {
  const next = new Set(set)
  if (next.has(value)) next.delete(value)
  else next.add(value)
  return next
}
