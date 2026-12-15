export function StatCard({
  label,
  value,
  accent,
  hint,
}: {
  label: string
  value: string
  accent?: boolean
  // Shown as a native tooltip on the whole card.
  hint?: string
}) {
  return (
    <div className="min-w-0 px-2 py-2" title={hint}>
      <div className="text-sm text-slate-400">{label}</div>
      <div className={`mt-1 text-lg font-semibold tracking-tight ${accent ? 'text-amber-300' : 'text-slate-100'}`}>
        {value}
      </div>
    </div>
  )
}
