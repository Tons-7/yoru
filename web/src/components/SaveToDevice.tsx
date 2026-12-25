import { toast } from '../lib/toast'
import type { ReactNode } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { cannotSave, retrySave, saveEpisodes, savedKey, useSaved, type SaveStatus } from '../lib/offline'
import { useAccess } from '../lib/queries'

function saveWords(s?: SaveStatus): string {
  switch (s?.phase) {
    case 'saving':
      return `Saving ${s.total ? Math.floor((s.done / s.total) * 100) : 0}%`
    case 'preparing':
      return 'Getting it ready'
    case 'waiting':
      return `Saving once the PC has it${s.percent != null ? ` · ${Math.floor(s.percent)}%` : ''}`
    case 'stopped':
      return 'Waiting to save'
    case 'paused':
      return 'Save paused'
    case 'failed':
      return "Couldn't save"
    default:
      return 'In line to save'
  }
}

function shortWords(s?: SaveStatus): string {
  switch (s?.phase) {
    case 'saving':
      return saveWords(s)
    case 'preparing':
      return 'Getting ready'
    case 'waiting':
    case 'stopped':
      return 'Waiting'
    case 'paused':
      return 'Paused'
    default:
      return 'In line'
  }
}

function Label({ icon, long, short }: { icon?: ReactNode; long: string; short: string }) {
  return (
    <>
      {icon}
      <span className="max-sm:hidden">{long}</span>
      <span className="leading-tight sm:hidden">{short}</span>
    </>
  )
}

export function SaveToDevice({
  animeId,
  episode,
  className,
  icon,
}: {
  animeId: number
  episode: number
  className: string
  icon?: ReactNode
}) {
  const access = useAccess()
  const navigate = useNavigate()
  const { saved, jobs, status } = useSaved()
  if (!access.data || access.data.host) return null
  const key = savedKey(animeId, episode)
  const job = jobs.find((j) => savedKey(j.animeId, j.episode) === key)
  const live = status.get(key)
  const now: SaveStatus | undefined = job?.paused && !live ? { phase: 'paused', done: 0, total: 0, bytes: 0 } : live
  const save = () => {
    const why = cannotSave()
    if (why) {
      toast(why, 'info', { label: 'How to', run: () => navigate('/saved') })
      return
    }
    saveEpisodes([{ animeId, episode }])
  }

  if (saved.some((e) => e.key === key)) {
    return (
      <Link to="/saved" className={`${className} text-emerald-300`}>
        <Label icon={icon} long="On this device" short="Saved" />
      </Link>
    )
  }
  if (live?.phase === 'failed' || job?.failed) {
    return (
      <button type="button" className={`${className} text-red-300`} onClick={() => retrySave(key)}>
        <Label icon={icon} long="Couldn't save · Try again" short="Try again" />
      </button>
    )
  }
  if (job) {
    return (
      <Link to="/saved" className={className}>
        <Label icon={icon} long={saveWords(now)} short={shortWords(now)} />
      </Link>
    )
  }
  return (
    <button type="button" className={className} onClick={save} title="Watch it here with the PC off">
      <Label icon={icon} long="Save to this device" short="Save here" />
    </button>
  )
}
