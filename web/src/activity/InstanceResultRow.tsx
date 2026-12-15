import type { InstanceSyncResult } from '../api/types'
import { StatusChip } from '../components/StatusChip'
import { absoluteTime, relativeTime } from '../lib/format'

export function InstanceResultRow({ result }: { result: InstanceSyncResult }) {
  return (
    <div className="py-2">
      <div className="grid grid-cols-2 items-center gap-x-3 gap-y-1 text-sm sm:grid-cols-[2fr_1fr_1fr_1fr_1fr]">
        <span className="font-medium text-slate-200 [overflow-wrap:anywhere]">{result.name}</span>
        <span className="hidden sm:block text-xs uppercase tracking-wide text-slate-500">{result.kind}</span>
        <div className="text-right sm:text-left"><StatusChip status={result.status} /></div>
        <span className="text-slate-400">
          Imported <span className="tabular-nums text-slate-200">{result.importedItems.toLocaleString()}</span>
        </span>
        <span className="text-right text-slate-400" title={absoluteTime(result.startedAt)}>
          {relativeTime(result.startedAt)}
        </span>
      </div>
      {result.error && <p className="mt-1 text-xs text-red-300 [overflow-wrap:anywhere]">{result.error}</p>}
    </div>
  )
}
