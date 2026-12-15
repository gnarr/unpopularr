import { Clapperboard, Music2, Tv } from 'lucide-react'
import type { ContentType } from '../api/types'

export const mediaTypes = {
  movie: { label: 'Movie', plural: 'Movies', icon: Clapperboard, color: 'text-sky-300' },
  series: { label: 'Series', plural: 'Series', icon: Tv, color: 'text-violet-300' },
  artist: { label: 'Artist', plural: 'Artists', icon: Music2, color: 'text-teal-300' },
}

export function TypeBadge({ type }: { type: ContentType }) {
  const { label, icon: Icon, color } = mediaTypes[type]
  return (
    <span title={label} className={`inline-flex size-9 shrink-0 items-center justify-center rounded-[10px] bg-current/10 ${color}`}>
      <Icon size={18} />
      <span className="sr-only">{label}</span>
    </span>
  )
}
