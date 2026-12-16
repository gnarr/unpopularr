import { Activity, LayoutGrid, Settings } from 'lucide-react'
import { Link, NavLink, useMatch } from 'react-router'
import { SyncBadge } from './SyncBadge'
import { useOnline } from '../lib/useOnline'

export function Header() {
  const activity = useMatch('/activity')
  const settings = useMatch('/settings')
  const online = useOnline()
  return (
    <header className="sticky top-0 z-20 border-b border-slate-800 bg-slate-950/95 pt-[env(safe-area-inset-top)] backdrop-blur">
      <div className="shell flex min-h-16 items-center gap-3 sm:gap-10">
        <Link to="/" aria-label="Unpopularr home" className="flex items-center gap-2 text-lg font-bold tracking-tight text-white">
          <img src="/icon-192.png" alt="" width="32" height="32" />
          <span className="hidden min-[420px]:inline">unpopular<span className="text-indigo-400">r</span></span>
        </Link>
        <nav className="ml-auto flex gap-4 sm:ml-0 sm:gap-7">
          <NavLink to="/" end className={activity || settings ? 'tab' : 'tab selected'}>
            <LayoutGrid size={16} /> Catalog
          </NavLink>
          <NavLink to="/activity" className="tab"><Activity size={17} /> Activity</NavLink>
          <NavLink to="/settings" className="tab"><Settings size={17} /> Settings</NavLink>
        </nav>
        <div className="ml-auto hidden sm:block">{online && <SyncBadge />}</div>
      </div>
    </header>
  )
}
