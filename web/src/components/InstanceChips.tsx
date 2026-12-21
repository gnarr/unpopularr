import type { InstanceReference } from '../api/types'
import { useInstanceMap } from '../api/queries'
import { arrName, deepLinkHref } from '../lib/deepLink'
import { absoluteTime, relativeTime } from '../lib/format'
import { ArrLinkIcon } from './ArrLinkIcon'

export function InstanceChips({ instances, action }: {
  instances: InstanceReference[]
  action?: (instance: InstanceReference) => React.ReactNode
}) {
  const instanceMap = useInstanceMap()

  return (
    <div className="flex flex-wrap gap-1">
      {instances.map((instance) => {
        const link = instanceMap.get(instance.id)
        const href = link ? deepLinkHref(link.externalUrl, instance.deepLinkPath) : null
        return (
          <span
            key={instance.id}
            title={`Last synced ${relativeTime(instance.lastSuccessfulSyncAt)} · ${absoluteTime(instance.lastSuccessfulSyncAt)}`}
            className="inline-flex items-center gap-1 [overflow-wrap:anywhere] text-xs text-slate-400"
          >
            {instance.name}
            {href && link && <ArrLinkIcon href={href} label={`Open in ${arrName(link.kind)}`} />}
            {link?.allowContentDeletion && action?.(instance)}
          </span>
        )
      })}
    </div>
  )
}
