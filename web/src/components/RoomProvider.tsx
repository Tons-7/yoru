import { useCallback, useEffect, useMemo, useState, type ReactNode } from 'react'
import { useNavigate } from 'react-router-dom'
import { RoomSessionContext, type RoomSession } from '../lib/roomSession'
import { leaveSeatToOtherTab, parseTogether, saveSeat, savedSeat, useRoom, type Seat, type TogetherLink } from '../lib/together'
import { toast } from '../lib/toast'

const ACTIVE_KEY = 'yoru.together.active'

function activeLink(): TogetherLink | null {
  try {
    return parseTogether(sessionStorage.getItem(ACTIVE_KEY) ?? '')
  } catch {
    return null
  }
}

function keepActive(link: TogetherLink | null) {
  try {
    if (link) sessionStorage.setItem(ACTIVE_KEY, link.href)
    else sessionStorage.removeItem(ACTIVE_KEY)
  } catch {}
}

export function RoomProvider({ children }: { children: ReactNode }) {
  const [together, setTogether] = useState<TogetherLink | null>(activeLink)
  const [seat, setSeat] = useState<Seat | null>(() => (together ? savedSeat(together) : null))
  const [players, setPlayers] = useState(0)
  const navigate = useNavigate()
  const room = useRoom(together, seat)
  const inRoom = !!together && !!seat && room.status === 'in'
  const isHost = !!room.me?.host
  const canPick = isHost || !!room.view?.anyone

  const connected = room.status === 'in'
  const open = useCallback(
    (link: TogetherLink) => {
      if (link.code === together?.code) {
        const moved = link.key === together.key && link.base !== together.base && together.base !== window.location.origin
        if (!moved || connected) return
      } else setSeat(savedSeat(link))
      setTogether(link)
      keepActive(link)
    },
    [together, connected],
  )
  const sit = useCallback((link: TogetherLink, next: Seat) => {
    saveSeat(link, next)
    setTogether(link)
    setSeat(next)
    keepActive(link)
  }, [])
  const drop = useCallback(() => {
    if (together) saveSeat(together, null)
    setTogether(null)
    setSeat(null)
    keepActive(null)
  }, [together])
  const act = room.act
  const leave = useCallback(() => {
    void act('leave').catch(() => setTimeout(() => void act('leave').catch(() => {}), 4000))
    drop()
  }, [act, drop])
  const attach = useCallback(() => {
    setPlayers((n) => n + 1)
    return () => setPlayers((n) => n - 1)
  }, [])

  const member = seat?.member
  useEffect(() => {
    if (!together || !member || typeof BroadcastChannel === 'undefined') return
    const channel = new BroadcastChannel(`yoru.together.seat.${together.code}.${member}`)
    let since = 0
    channel.onmessage = (e: MessageEvent<string>) => {
      if (e.data === 'who' && since) channel.postMessage('mine')
      if (e.data === 'mine' ? !since : e.data === 'taken' && since && Date.now() - since > 1000) {
        leaveSeatToOtherTab(together)
        setSeat(null)
      }
    }
    channel.postMessage('who')
    const settled = window.setTimeout(() => {
      since = Date.now()
      channel.postMessage('taken')
    }, 300)
    return () => {
      window.clearTimeout(settled)
      channel.close()
    }
  }, [together, member])

  const ended = !!seat && room.status === 'ended'
  useEffect(() => {
    if (!ended) return
    const soon = window.setTimeout(() => {
      toast('The room has ended.', 'info')
      drop()
    }, 0)
    return () => window.clearTimeout(soon)
  }, [ended, drop])

  const unseated = !!seat && room.status === 'unseated'
  const state = room.view?.state
  const back = together && state ? `/watch/${state.animeId}/${state.episode}` : ''
  useEffect(() => {
    if (!unseated || !together) return
    const soon = window.setTimeout(() => {
      const gone = "You're no longer in the room. Join again to go back in."
      if (new URLSearchParams(window.location.search).has('together') || window.location.pathname === back) {
        toast(gone, 'info')
        saveSeat(together, null)
        setSeat(null)
        return
      }
      const link = `${back}?together=${encodeURIComponent(together.href)}`
      toast(gone, 'info', back ? { label: 'Join again', run: () => void navigate(link) } : undefined)
      drop()
    }, 0)
    return () => window.clearTimeout(soon)
  }, [unseated, together, back, drop, navigate])

  const browsing = players === 0
  const saidBrowsing = !!room.me?.browsing
  useEffect(() => {
    if (!inRoom || saidBrowsing === browsing) return
    const soon = window.setTimeout(() => void act('browsing', { browsing }).catch(() => {}), browsing ? 400 : 0)
    return () => window.clearTimeout(soon)
  }, [inRoom, browsing, saidBrowsing, act])

  const value = useMemo<RoomSession>(
    () => ({ together, seat, invite: room.invite ?? seat?.invite ?? (isHost ? together?.href : undefined), room, inRoom, isHost, canPick, open, sit, leave, drop, attach }),
    [together, seat, room, inRoom, isHost, canPick, open, sit, leave, drop, attach],
  )
  return <RoomSessionContext value={value}>{children}</RoomSessionContext>
}
