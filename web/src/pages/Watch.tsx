import { useCallback, useEffect, useEffectEvent, useMemo, useRef, useState } from 'react'
import { useIsMutating, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, NavigationType, useLocation, useNavigate, useNavigationType, useSearchParams } from 'react-router-dom'
import {
  api,
  ApiError,
  beacon,
  fetchAuthed,
  query,
  type Episode,
  type FollowState,
  type PlaySession,
  type SkipMarkResult,
  type SkipRange,
  SOUND_PREFS,
  type SoundOptions,
  type StreamInfo,
  type UpNextItem,
  type VoiceLevel,
} from '../lib/api'
import { airTime, bytes, cx, languageName, relativeTime, whenLabel } from '../lib/format'
import { setFocus } from '../lib/focus'
import { whyNoAlerts } from '../lib/alerts'
import { partName } from '../lib/cards'
import { partMoving } from '../lib/setupGuide'
import {
  applyFollow,
  refreshDownloads,
  newToYou,
  refreshListState,
  useAccess,
  useDownloadQueue,
  useDownloads,
  useEpisodes,
  useFranchise,
  useNow,
  usePrefs,
  useRecommendations,
  useSetNotify,
  useAlertsOff,
  useSetPref,
  useSetup,
  useTrackerNames,
  useTrackers,
  type Download,
  type Season,
} from '../lib/queries'
import { episodeSpan, type DownloadPart } from '../lib/downloads'
import {
  focusComposer,
  joinRoom,
  parseTogether,
  roomInfo,
  useChatShown,
  useFullscreenOn,
  useOverlay,
  useTogetherSync,
  useUnread,
  type RoomPick,
} from '../lib/together'
import { useRoomSession } from '../lib/roomSession'
import { JoinCard, StrayCard, TogetherToasts } from '../components/Together'
import { ChatIcon, QuickSay, RoomPanel, RoomRow, type RoomPanelProps } from '../components/RoomPanel'
import { SaveToDevice } from '../components/SaveToDevice'
import { toast } from '../lib/toast'
import { avatarForRoom, useProfile, useRoomName } from '../lib/profile'
import { noteFinished, saveNextAfter } from '../lib/offline'
import { Anime4KDialog } from '../components/Anime4KDialog'
import { SmoothDialog } from '../components/SmoothDialog'
import { NoRoomNote } from '../components/NoRoomNote'
import {
  rateLabel,
  useKnownScreenHz,
  useKnownSourceHz,
  useRunningFps,
  asSmoothRate,
  deviceSmooth,
  forgetSmoothFailure,
  setDeviceSmooth,
  smoothHere,
  type SmoothRate,
  type SmoothState,
} from '../player/smooth'
import { EpisodeList } from '../components/EpisodeList'
import { episodeTitle, isUnaired, notOutNumbers } from '../lib/episodes'
import { useLookAgain, type MissingEpisode } from '../lib/lookAgain'
import { useDeviceWord } from '../lib/shelf'
import { ReleasePicker } from '../components/ReleasePicker'
import { OpenInApp } from '../components/OpenInApp'
import { stepsOutOfWatch } from '../components/places'
import { StatusMenu } from '../components/StatusMenu'
import { Button, ErrorState, LinkButton, Skeleton } from '../components/ui'
import { RateDialog } from '../components/Rating'
import { PopSheet } from '../components/PopSheet'
import { Sheet } from '../components/Sheet'
import { useCardSize, useDismiss, useDocumentTitle, useEscapeLayer, useMediaQuery, useSidewaysPhone, type CardSize } from '../lib/hooks'
import { useRevealed } from '../lib/spoilers'
import { buttonClass, overlayButton as button } from '../lib/ui'
import { getSleep, noteAutoStart, noteInput, setSleep, unattendedRun, useNoteInput, useSleep, type Unattended } from '../lib/watching'

type AudioChoice = 'sub' | 'dub' | 'either'
import { Player, type PlaybackSettings, type PlayerControls, type PlayerFacts } from '../player/Player'
import { StartingSteps, type Starting } from '../player/Starting'
import { ActionRow, ChoiceRow, Choices, PanelGroup, SegmentRow, SwitchRow } from '../player/panel'
import { SKIP_MODES, skipMode } from '../player/skipMode'
import { skipKind, warmPlayer } from '../player/hooks'
import { keyHint } from '../lib/keymap'
import { useGlide, useSmoothHeight, whenStill } from '../lib/motion'
import { airplayHere } from '../player/airplay'
import { castPlace } from '../player/cast'
import { deviceCaps } from '../player/decode'
import { cellular, higherStep, lowerStep, SAVER, setOnMobile, setSitting, stepBytes, streamChoice, useNetwork } from '../player/network'
import { MobileDataCard, NetworkNote } from '../components/MobileData'
import { asSubLook, type SubLook } from '../player/subLook'
import {
  currentVideo,
  minimize,
  tellMiniCorner,
  togglePlay,
  unminimize,
  useCurrentVideo,
  useDockDrag,
  useFloating,
  usePlayingNow,
  type Corner,
} from '../lib/miniplayer'
import {
  deviceUpscale,
  forgetAutoTier,
  lowerTier,
  setDeviceUpscale,
  stepAutoDown,
  upscaleHere,
  useAutoTier,
  useUpscaleRunning,
} from '../player/anime4k'

const STEADY_SECONDS = 60

export function Watch({
  animeId,
  episode,
  mini = false,
  onGo,
  onClose,
}: {
  animeId: string
  episode: string
  mini?: boolean
  onGo?: (path: string) => void
  onClose?: () => void
}) {
  const id = Number(animeId)
  const ep = Number(episode)
  const routerNavigate = useNavigate()
  const navigate = useCallback(
    (path: string) => {
      if (mini && onGo && path.startsWith('/watch/')) onGo(path)
      else
        void routerNavigate(path, {
          replace: path.startsWith('/watch/') && window.location.pathname.startsWith('/watch/'),
        })
    },
    [mini, onGo, routerNavigate],
  )
  useEffect(warmPlayer, [])
  const dock = useDockDrag(mini)
  const miniCorner = mini ? dock.corner : null
  useEffect(() => {
    tellMiniCorner(miniCorner)
    return () => tellMiniCorner(null)
  }, [miniCorner])
  const floating = useFloating()
  const wide = useMediaQuery('(min-width: 40rem)')
  const thisDevice = `This ${useDeviceWord()}`
  const side = useMediaQuery('(min-width: 80rem)')
  const sideways = useSidewaysPhone()
  const [miniLeft, setMiniLeft] = useState<number | null>(null)
  const playerControls = useRef<PlayerControls>(null)
  const [facts, setFacts] = useState<PlayerFacts>({})
  const [avSheet, setAvSheet] = useState(false)
  useEffect(() => {
    if (!mini) unminimize()
  }, [mini])
  const onMinimize = useCallback(() => {
    minimize()
    const steps = stepsOutOfWatch()
    if (steps) void routerNavigate(steps)
    else void routerNavigate(`/anime/${id}`)
  }, [routerNavigate, id])
  const [focused, setFocused] = useState(false)
  if (focused && (mini || !wide)) setFocused(false)
  const focus = focused && !mini
  const toggleFocus = useCallback(() => setFocused((v) => !v), [])
  const keepPlace = useRef(false)
  const switchFocus = useCallback((on: boolean) => {
    keepPlace.current = !!document.activeElement?.matches('[data-focus-switch]:focus-visible')
    setFocused(on)
  }, [])
  useEffect(() => {
    if (keepPlace.current) document.querySelector<HTMLElement>('[data-focus-switch]')?.focus({ preventScroll: true })
    keepPlace.current = false
  }, [focus])
  useEffect(() => {
    setFocus(focus)
    return () => setFocus(false)
  }, [focus])
  useEffect(() => {
    if (!focus) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || document.fullscreenElement) return
      if (document.querySelector('[role="menu"], [role="dialog"], [role="listbox"], [data-end-screen], [data-playback-info]')) return
      switchFocus(false)
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [focus, switchFocus])
  const qc = useQueryClient()

  const prefs = usePrefs(id)
  const setPref = useSetPref()
  const episodes = useEpisodes(id)

  const effective = prefs.data?.effective ?? {}
  const flag = (key: string) => effective[key] === 'true'
  const subLanguagesRaw = effective['subtitle.languages']
  const subLanguages = useMemo(() => {
    try {
      const parsed = JSON.parse(subLanguagesRaw || '["en"]')
      return Array.isArray(parsed) && parsed.length > 0 ? (parsed as string[]) : ['en']
    } catch {
      return ['en']
    }
  }, [subLanguagesRaw])
  const accessKnown = useAccess()
  const onHost = accessKnown.data?.host === true
  const [browserHere, setBrowserHere] = useState(false)
  const [openedWith, setOpenedWith] = useState<{ key: string; audio?: string; player?: string } | null>(null)
  const atOpen =
    openedWith?.key === `${id}-${ep}`
      ? openedWith
      : { audio: effective['audio.prefer'], player: effective['playback.player'] }
  const external = onHost && !browserHere && atOpen.player !== 'browser' && !!atOpen.player

  const overrides = prefs.data?.overrides ?? {}
  const setFlag = (key: string) => (v: boolean) =>
    setPref.mutate({
      key,
      value: String(v),
      animeId: key in overrides ? id : undefined,
    })

  const epKey = `${id}-${ep}`

  const [rawFor, setRawFor] = useState('')
  const allowRaw = rawFor === epKey
  const setAllowRaw = (on: boolean) => setRawFor(on ? epKey : '')

  const [audioPick, setAudioPick] = useState<{ key: number; audio: AudioChoice } | null>(null)
  const audio = audioPick?.key === id ? audioPick.audio : null
  const setAudio = (a: AudioChoice | null) => {
    setAudioPick(a ? { key: id, audio: a } : null)
    if (a) setPref.mutate({ key: 'audio.prefer', value: a, animeId: id })
  }
  const wantAudio: AudioChoice =
    audio ?? ((atOpen.audio as AudioChoice | undefined) ?? 'sub')

  const [params] = useSearchParams()
  const [hashPick, setHashPick] = useState<{ key: string; hash: string } | null>(() => {
    const hash = params.get('hash')
    return hash ? { key: epKey, hash } : null
  })
  const infoHash = hashPick?.key === epKey ? hashPick.hash : undefined
  const setInfoHash = (hash?: string) => setHashPick(hash ? { key: epKey, hash } : null)
  const [picking, setPicking] = useState(false)
  const [pickingFor, setPickingFor] = useState(epKey)
  if (pickingFor !== epKey) {
    setPickingFor(epKey)
    setPicking(false)
  }
  const [inApp, setInApp] = useState(false)
  if (mini && picking) setPicking(false)
  if (mini && inApp) setInApp(false)

  const session = useRoomSession()
  const { together, seat, invite, room, inRoom, isHost, canPick } = session
  const linkParam = params.get('together') ?? ''
  if (!browserHere && (together || parseTogether(linkParam))) setBrowserHere(true)
  const hashParam = params.get('hash')
  useEffect(() => {
    const next = parseTogether(linkParam)
    if (!next) return
    session.open(next)
    if (hashParam) setHashPick({ key: epKey, hash: hashParam })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [linkParam])
  const toasts = useOverlay()
  const seated = !!together && !!seat
  const roomLive = seated && !!room.view && (room.status === 'in' || room.status === 'connecting')
  const full = useFullscreenOn()
  const [pageChat, setPageChat] = useChatShown('page')
  const [focusChat, setFocusChat] = useChatShown('focus')
  const [fullChat, setFullChat] = useChatShown('full')
  const [quick, setQuick] = useState(false)
  if (quick && !(full && roomLive)) setQuick(false)
  const [sheet, setSheet] = useState(false)
  const sheetShown = sheet && roomLive && !wide && !mini && !focus
  const docked = focus && seated && focusChat
  const fullChatShown = full && fullChat && roomLive && !mini
  useDismiss(() => setSheet(false), sheetShown)
  const chatSeen = roomLive && (full ? fullChat : focus ? focusChat : wide ? pageChat : sheetShown)
  const unread = useUnread(room, chatSeen)
  const playerBox = useRef<HTMLDivElement>(null)
  useGlide(playerBox, mini ? 'mini' : focus ? (docked ? 'focus-chat' : 'focus') : 'page')
  const [playerHeight, setPlayerHeight] = useState(0)
  const measured = !mini && !focus && (side || sheetShown)
  useEffect(() => {
    const el = playerBox.current
    if (!el || !measured) return
    const sizing = new ResizeObserver(() => setPlayerHeight(el.offsetHeight))
    sizing.observe(el)
    return () => sizing.disconnect()
  }, [measured])
  const [sheetTop, setSheetTop] = useState(0)
  useEffect(() => {
    if (!sheetShown) return
    const place = () => {
      const el = playerBox.current
      if (el) whenStill(el, () => setSheetTop(Math.max(0, Math.round(el.getBoundingClientRect().bottom))))
    }
    place()
    window.addEventListener('resize', place)
    window.addEventListener('scroll', place, { passive: true })
    return () => {
      window.removeEventListener('resize', place)
      window.removeEventListener('scroll', place)
    }
  }, [sheetShown, playerHeight])
  const trackers = useTrackers()
  const account = (provider: string) => trackers.data?.trackers.find((t) => t.provider === provider)?.user
  const trackerName = account('anilist') || account('mal') || ''
  const roomVideo = useCurrentVideo()
  const roomState = room.view?.state
  const roomKey = roomState ? `${roomState.animeId}-${roomState.episode}` : ''
  const roomPath =
    roomState && together
      ? `/watch/${roomState.animeId}/${roomState.episode}?together=${encodeURIComponent(together.href)}`
      : ''
  const [ackKey, setAckKey] = useState('')
  const following = useRef(false)
  const offRoom = inRoom && !!roomState && (roomState.animeId !== id || roomState.episode !== ep)
  const [heldKey, setHeldKey] = useState('')
  const straying = offRoom && !canPick && roomKey === ackKey && !following.current
  if (straying && heldKey !== epKey) setHeldKey(epKey)
  if (heldKey && (heldKey !== epKey || roomKey === epKey || !together) && !straying) setHeldKey('')
  const strayed = straying || (offRoom && canPick && heldKey === epKey)

  const roomAudio = inRoom ? roomState?.audio : undefined
  const hears = useRef<'sub' | 'dub' | undefined>(undefined)
  useEffect(() => {
    const mine = (canPick && hears.current) || wantAudio
    if (roomAudio && (roomAudio !== mine || (!canPick && !prefs.isSuccess))) setAudioPick({ key: id, audio: roomAudio })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [roomAudio, id, ep])
  const heardAudio = useRef({ key: '', audio: roomAudio })
  useEffect(() => {
    if (!roomAudio) return
    const was = heardAudio.current
    heardAudio.current = { key: roomKey, audio: roomAudio }
    if (!canPick && was.key === roomKey && was.audio !== roomAudio) setHashPick(null)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [roomKey, roomAudio])
  const pickAudio = (a: AudioChoice) => {
    if (inRoom && !canPick) {
      toast('The host picks the audio in this room.', 'info')
      return
    }
    if (inRoom) void room.act('audio', { audio: a === 'dub' ? 'dub' : 'sub' }).catch(() => toast('The room kept its audio. Pick it again to try once more.'))
    if (a !== wantAudio) setHashPick(null)
    setAudio(a)
  }

  const prefsFailed = prefs.isError && !prefs.data
  const refetchPrefs = prefs.refetch
  useEffect(() => {
    if (!prefsFailed) return
    const again = window.setTimeout(() => void refetchPrefs(), 5000)
    return () => window.clearTimeout(again)
  }, [prefsFailed, refetchPrefs])
  const firstPage = useLocation().key === 'default'
  const [cameBack] = useState(useNavigationType() === NavigationType.Pop && !firstPage)
  const arrivedAt = useRef('')
  const playerMovedTo = useRef('')
  const play = useQuery({
    enabled: id !== 0 && ep > 0 && !!prefs.data && (accessKnown.isSuccess || accessKnown.isError) && !strayed,
    queryKey: ['play', id, ep, external, allowRaw, wantAudio, infoHash],
    queryFn: async ({ signal }) => {
      const place = `${epKey} ${external}`
      const arrival =
        playerMovedTo.current === epKey
          ? 'moved'
          : arrivedAt.current === '' && cameBack
            ? 'back'
            : arrivedAt.current !== place
              ? 'open'
              : undefined
      const session = await api.post<PlaySession>('/api/play', {
        animeId: id, episode: ep, external, allowRaw, audio: audio ?? undefined, infoHash, arrival,
      }, signal)
      arrivedAt.current = place
      playerMovedTo.current = ''
      return session
    },
    retry: false,
    staleTime: 'static',
    gcTime: 0,
  })
  if (play.data && openedWith?.key !== epKey) {
    setOpenedWith({ key: epKey, audio: effective['audio.prefer'], player: effective['playback.player'] })
  }
  const [tries, setTries] = useState(0)
  const searchAgain = () => {
    setTries((n) => n + 1)
    void qc.cancelQueries({ queryKey: ['play', id, ep] }).then(() => play.refetch())
  }

  const playingInMpv = !!play.data && play.data.player !== 'browser'
  const followPlayer = (animeId: number, episode: number) => {
    if (play.data?.player !== effective['playback.player']) return
    playerMovedTo.current = `${animeId}-${episode}`
    navigate(`/watch/${animeId}/${episode}`)
  }

  const showTitleRef = useRef('')
  const pageKey = `${id}-${ep}`
  const withRoom = useRef(false)
  const cameForRoom = useRef(!!linkParam)
  const lastRoomKey = useRef('')
  useEffect(() => {
    if (linkParam) cameForRoom.current = true
  }, [linkParam])
  useEffect(() => {
    if (!inRoom || !together || !roomState) return
    const moved = lastRoomKey.current !== '' && lastRoomKey.current !== roomKey
    const arrived = cameForRoom.current
    lastRoomKey.current = roomKey
    cameForRoom.current = false
    setAckKey(roomKey)
    if (pageKey === roomKey) {
      withRoom.current = true
      if (arrived && !canPick && roomState.infoHash && hashPick?.key !== roomKey) {
        setHashPick({ key: roomKey, hash: roomState.infoHash })
      }
      return
    }
    if (!arrived && !(withRoom.current && moved)) {
      withRoom.current = false
      return
    }
    following.current = true
    if (roomState.infoHash) setHashPick({ key: roomKey, hash: roomState.infoHash })
    navigate(roomPath)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [inRoom, roomKey, pageKey])
  useEffect(() => {
    if (!offRoom) following.current = false
  }, [offRoom, id, ep])
  const playedHash = play.data?.infoHash
  useEffect(() => {
    if (!inRoom || !roomState || !playedHash || !offRoom || following.current || !canPick || strayed) return
    if (getSleep().kind === 'fired') setSleep({ kind: 'off' })
    void room
      .act('episode', {
        animeId: id, episode: ep, infoHash: playedHash, title: showTitleRef.current, audio: hears.current ?? roomAudio ?? 'sub',
        position: play.data?.startAt ?? 0,
      })
      .catch(() => toast("The room didn't switch to this episode. Open it again to try once more."))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [inRoom, playedHash, id, ep, strayed])
  const tellRelease = useEffectEvent((animeId: number, episode: number, infoHash: string) => {
    if (!roomState || offRoom || !isHost || roomState.infoHash === infoHash.toLowerCase()) return
    void room.act('release', { animeId, episode, infoHash }).catch(() => {})
  })
  useEffect(() => {
    if (inRoom && playedHash) tellRelease(id, ep, playedHash)
  }, [inRoom, playedHash, id, ep])
  const unshared = offRoom && canPick && !!play.data && !play.data.infoHash

  const watching = room.view?.members.length ?? 0
  const roomTitle = room.view?.title ?? ''
  const atRoom = inRoom && !offRoom
  useTogetherSync(roomVideo, atRoom ? room : null)
  const attach = session.attach
  useEffect(() => (atRoom ? attach() : undefined), [atRoom, attach])
  const suggest = useMutation({
    meta: { inline: true },
    mutationFn: () => room.act('suggest', { animeId: id, episode: ep, title: showTitleRef.current }),
    onSuccess: () => {
      toast('Suggested to the room.', 'info')
      navigate(roomPath)
    },
  })

  const [naming, setNaming] = useState(false)
  const openingRoom = useRef<AbortController | null>(null)
  const startTogether = useMutation({
    meta: { inline: true },
    mutationFn: async (name: string) => {
      const stop = new AbortController()
      openingRoom.current = stop
      const avatar = await avatarForRoom()
      const made = await api.post<{ link: string; member: string; token: string; homeOnly?: boolean }>(
        '/api/together',
        {
          name, animeId: id, episode: ep, infoHash: play.data?.infoHash, title: showTitleRef.current,
          position: castPlace(epKey) ?? currentVideo()?.currentTime ?? 0, playing: !(currentVideo()?.paused ?? true),
          audio: hears.current ?? 'sub', avatar,
        },
        stop.signal,
      )
      return { ...made, path: `/watch/${id}/${ep}` }
    },
    onSuccess: (r) => {
      const shared = parseTogether(r.link)
      if (!shared) return
      if (r.homeOnly) toast('This link works only on your home network.', 'info')
      const href = `${window.location.origin}/together/${shared.code}?k=${shared.key}`
      const here = { ...shared, base: window.location.origin, href }
      session.sit(here, { member: r.member, token: r.token, invite: r.link })
      const to = `${r.path}?together=${encodeURIComponent(href)}`
      if (window.location.pathname === r.path) void routerNavigate(to, { replace: true })
      else toast('Your room is open.', 'info', { label: 'Go to it', run: () => void routerNavigate(to) })
    },
  })
  const watchHere = `/watch/${id}/${ep}${together ? `?together=${encodeURIComponent(together.href)}` : ''}`
  const stripLink = () => {
    if (!mini && linkParam) routerNavigate(`/watch/${id}/${ep}`, { replace: true })
  }
  const dropRoom = () => {
    session.drop()
    stripLink()
  }
  const leaveTogether = () => {
    session.leave()
    stripLink()
  }
  const hadRoom = useRef(false)
  useEffect(() => {
    if (together) hadRoom.current = true
    else if (hadRoom.current) {
      hadRoom.current = false
      stripLink()
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [!together])
  useEffect(() => {
    if (!together || seat) return
    let live = true
    roomInfo(together).catch((err: Error) => {
      if (!live || err instanceof TypeError) return
      toast(err.message, 'info')
      dropRoom()
    })
    return () => {
      live = false
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [together?.code, !!seat])

  const source = playingInMpv ? undefined : play.data?.streamUrl
  const soundOptions = useMemo<SoundOptions>(
    () => ({
      voice: (effective['playback.voice'] || 'off') as VoiceLevel,
      night: flag('playback.night'),
      headphones: flag('playback.headphones'),
      mono: flag('playback.mono'),
      boost: (effective['playback.boost'] || 'off') as VoiceLevel,
    }),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- effective and flag follow prefs.data
    [prefs.data],
  )
  const soundAtOpen = useRef(soundOptions)
  soundAtOpen.current = soundOptions
  const setSoundMutate = setPref.mutate
  const soundProp = useMemo(
    () => ({
      options: soundOptions,
      onChange: (next: SoundOptions) => {
        for (const key of Object.keys(SOUND_PREFS) as (keyof SoundOptions)[]) {
          if (next[key] !== soundOptions[key]) setSoundMutate({ key: SOUND_PREFS[key], value: String(next[key]) })
        }
      },
    }),
    [soundOptions, setSoundMutate],
  )
  const [convertAll, setConvertAll] = useState<string | null>(null)
  const strict = !!source && convertAll === source
  const net = useNetwork()
  const access = useAccess()
  const away = net.cellular === true || (access.data ? !!access.data.away : access.isError)
  const askAccess = access.refetch
  const mayLeaveHome = !!play.data && access.data?.host === false && cellular() === null
  useEffect(() => {
    if (!mayLeaveHome) return
    const again = window.setInterval(() => void askAccess(), 60_000)
    return () => window.clearInterval(again)
  }, [mayLeaveHome, askAccess])
  const [stepped, setStepped] = useState<{ source: string; step: string; up?: boolean } | null>(null)
  const lowerings = useRef({ source: '', count: 0 })
  const savingPref = useIsMutating({ mutationKey: ['set-pref'] }) > 0
  const softenWanted = flag('playback.soften_flashing')
  const [soften, setSoften] = useState(softenWanted)
  if (!savingPref && soften !== softenWanted) setSoften(softenWanted)
  const roomName = useRoomName(trackerName, access.data?.host)
  const profile = useProfile()
  const choice = streamChoice(net, away, stepped && stepped.source === source ? stepped.step : undefined)
  const lastPosition = useRef<{ key?: string; at: number }>({ at: 0 })
  const [resumeAt, setResumeAt] = useState<{ key: string; at: number } | null>(null)
  const reopenHere = () => {
    if (lastPosition.current.key === epKey) setResumeAt({ key: epKey, at: lastPosition.current.at })
  }
  const chosen = !!infoHash || !!play.data?.picked
  const letGo = useRef<{ key: string; hash?: string } | null>(null)
  const backToAutomatic = useMutation({
    mutationFn: () => api.post('/api/play/automatic', { animeId: id, episode: ep }),
    onSuccess: () => {
      letGo.current = { key: epKey, hash: playedHash ?? infoHash }
      if (infoHash) {
        setInfoHash(undefined)
        return
      }
      const here = currentVideo()?.currentTime || lastPosition.current.at
      if (!endedNow.current && lastPosition.current.key === epKey) setResumeAt({ key: epKey, at: here })
      void qc.resetQueries({ queryKey: ['play', id, ep] })
    },
  })
  useEffect(() => {
    const was = letGo.current
    if (!playedHash || !was) return
    letGo.current = null
    if (was.key === epKey && was.hash === playedHash) toast('Nothing better found, so this release stays.', 'info')
  }, [playedHash, epKey])
  const [noteClosed, setNoteClosed] = useState<string | null>(null)
  const pick = `${wantAudio} ${infoHash ?? ''}`
  const look = `${choice.step ?? ''} ${soften}`
  const lastOpened = useRef({ key: epKey, look, pick })
  useEffect(() => {
    const here = lastPosition.current
    const was = lastOpened.current
    lastOpened.current = { key: epKey, look, pick }
    if (was.key !== epKey || here.key !== epKey || here.at <= 0) return
    if (was.pick !== pick ? !endedNow.current : was.look !== look) setResumeAt({ key: epKey, at: here.at })
  }, [look, pick, epKey])
  const reopening = useRef<string | undefined>(undefined)
  const soundPlace = `${source} ${wantAudio}`
  const pickedTrack = useRef<{ place: string; track: number } | null>(null)
  const rememberTrack = useCallback(
    (track: number) => {
      pickedTrack.current = { place: soundPlace, track }
    },
    [soundPlace],
  )
  const stream = useQuery({
    enabled: !!source && !choice.card && !access.isPending,
    queryKey: ['stream', id, ep, source, wantAudio, strict, choice.step, soften],
    queryFn: async ({ signal }) => {
      const again = reopening.current
      reopening.current = undefined
      const open = async () =>
        api.post<StreamInfo>(
          `/api/stream/open${query({
            id, episode: ep, source, audio: wantAudio, caps: await deviceCaps(strict), quality: choice.step, again, ...soundAtOpen.current,
            airplay: airplayHere() || undefined,
            track: pickedTrack.current?.place === soundPlace ? pickedTrack.current.track : undefined,
            at: lastPosition.current.key === epKey && !endedNow.current ? Math.floor(lastPosition.current.at) || undefined : undefined,
          })}`,
          undefined,
          signal,
        )
      return open().catch(async (e: unknown) => {
        await new Promise((r) => setTimeout(r, 1000))
        if (signal.aborted) throw e
        return open()
      })
    },
    retry: false,
    staleTime: 'static',
    gcTime: 0,
  })
  const heard = stream.data?.audio?.[stream.data.audioTrack ?? 0]
  hears.current =
    wantAudio !== 'either' ? wantAudio
    : !stream.data ? undefined
    : /^(en|eng|english)$/i.test(heard?.language ?? '') || (!heard?.language && /\b(english|dub)\b/i.test(heard?.title ?? '')) ? 'dub'
    : 'sub'
  const attachedId = stream.data?.id
  useEffect(() => {
    if (attachedId) setResumeAt(null)
  }, [attachedId])
  const place = `${epKey} ${soundPlace} ${strict}`
  const [shownAs, setShownAs] = useState({ place: '', soften })
  useEffect(() => {
    if (attachedId) setShownAs({ place, soften })
  }, [attachedId, place, soften])
  const switching =
    stream.data || stream.isError || choice.card || shownAs.place !== place
      ? undefined
      : shownAs.soften !== soften
        ? `Soften flashing is ${soften ? 'on' : 'off'}`
        : 'Switching quality'

  const startingNote = useStartingNote(
    id,
    ep,
    episodes.data?.items.find((e) => e.number === ep)?.display ?? ep,
    play.isLoading || (!!source && stream.isLoading),
    !!play.data,
    tries,
  )

  const [lengthFor, setLengthFor] = useState<{ key: string; seconds: number } | null>(null)
  const episodeLength = lengthFor?.key === epKey ? lengthFor.seconds : 0
  useEffect(() => {
    const seconds = Math.round(stream.data?.duration ?? 0)
    if (seconds > 0) setLengthFor({ key: epKey, seconds })
  }, [stream.data?.duration, epKey])

  const skips = useQuery({
    enabled: id !== 0 && ep > 0 && episodeLength > 0 && !!stream.data,
    queryKey: ['skips', id, ep, source, episodeLength],
    queryFn: () =>
      api.get<{ ranges: SkipRange[]; finding: boolean; later: boolean; share: boolean }>(
        `/api/episode/skips${query({ anime: id, episode: ep, duration: episodeLength })}`,
      ),
    staleTime: 60 * 60_000,
    refetchInterval: (q) => (q.state.data?.finding ? 5000 : q.state.data?.later ? 60_000 : false),
    refetchIntervalInBackground: true,
  })
  const refetchSkips = skips.refetch
  const skipMarks = useMemo(
    () => ({
      mark: (kind: 'op' | 'ed', start: number, end: number) =>
        api
          .post<SkipMarkResult>('/api/episode/skips/mark', { animeId: id, episode: ep, kind, start, end, duration: episodeLength })
          .then((saved) => {
            void refetchSkips()
            return saved
          }),
      forget: () =>
        api.post('/api/episode/skips/forget', { animeId: id, episode: ep }).then(() => {
          void refetchSkips()
        }),
    }),
    [id, ep, episodeLength, refetchSkips],
  )
  const voteSkip = useCallback(
    (skipId: string, up: boolean) => beacon('/api/episode/skips/vote', { id: skipId, up }),
    [],
  )
  const wrongSkip = useCallback(
    (kind: 'op' | 'ed') =>
      void api
        .post('/api/episode/skips/vote', { animeId: id, episode: ep, kind, up: false })
        .then(() => refetchSkips())
        .catch(() => {}),
    [id, ep, refetchSkips],
  )

  const download = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post('/api/download', { animeId: id, episode: ep }),
    onSuccess: () => refreshDownloads(qc),
  })
  const resetDownload = download.reset
  useEffect(() => resetDownload(), [id, ep, resetDownload])

  const hash = play.data?.infoHash
  const downloads = useDownloads((d) => {
    const own: (Download & { parts?: DownloadPart[] }) | undefined = d.items.find((it) => !!hash && it.infoHash === hash)
    const parts = own?.parts ?? []
    const part = parts.length > 1 ? parts.find((p) => p.fileIndex === play.data?.fileIndex) : undefined
    const video = parts.length > 1 ? part : parts[0]
    const inVideo = video?.also ? [video.epKey, ...video.also] : []
    return {
      beside: inVideo.includes(String(ep)) ? inVideo : [],
      playing: own && {
        infoHash: own.infoHash,
        file: part?.fileIndex,
        kept: part?.kept ?? own.kept,
        totalBytes: part?.size ?? own.totalBytes,
      },
      held: d.items.some((it) => {
        const pieces = (it as Download & { parts?: DownloadPart[] }).parts ?? []
        return (
          pieces.some((p) => p.complete && (p.animeId ?? it.animeId) === id && [p.epKey, ...(p.also ?? [])].includes(String(ep))) ||
          (pieces.length < 2 && it.animeId === id && it.episodes.includes(String(ep)) && it.percent >= 100)
        )
      }),
    }
  })
  const queue = useDownloadQueue()
  const inLine = queue.data?.items.find((q) => q.animeId === id && q.epKey === String(ep))
  const queued =
    (download.isSuccess && queue.dataUpdatedAt < download.submittedAt) || (!!inLine && inLine.state !== 'failed')
  const cache = useQuery({
    enabled: play.data?.source === 'torrent',
    queryKey: ['cache'],
    queryFn: () => api.get<{ budget: number }>('/api/cache'),
    staleTime: 60_000,
  })
  const playing = downloads.data?.playing
  const overBudget = !!playing && !playing.kept && !!cache.data?.budget && playing.totalBytes > cache.data.budget
  const keep = useMutation({
    meta: { inline: true },
    mutationFn: () =>
      api.post(`/api/downloads/${playing!.infoHash}${playing!.file === undefined ? '' : `/files/${playing!.file}`}/keep`),
    onSuccess: () => refreshDownloads(qc),
  })
  const held = !!downloads.data?.held
  const inVideo = downloads.data?.beside ?? []
  const earlier = inVideo.slice(0, Math.max(inVideo.indexOf(String(ep)), 0))
  const further = inVideo.slice(earlier.length + 1)
  const videoStart = Number(earlier[0] ?? ep)
  const videoEnd = Number(further.at(-1) ?? ep)
  const videoNote =
    earlier.length > 0
      ? `In one video with episode${earlier.length > 1 ? 's' : ''} ${episodeSpan(earlier)}, which play${earlier.length > 1 ? '' : 's'} first.`
      : further.length > 0
        ? `This video also holds episode${further.length > 1 ? 's' : ''} ${episodeSpan(further)}.`
        : ''

  const detail = useQuery({
    enabled: id !== 0,
    queryKey: ['anime', id],
    queryFn: () =>
      api.get<{
        title: string
        listStatus?: string
        score?: number
        notify?: FollowState
        status?: string
        episodes?: number
        cover?: string
        anime?: { duration?: number | null }
      }>(`/api/anime/${id}`),
    staleTime: 5 * 60_000,
  })

  const dropped = detail.data?.listStatus === 'DROPPED'

  const list = episodes.data?.items ?? []
  const current = list.find((e) => e.number === ep)
  const skipFiller = flag('playback.skip_filler')
  const now = useNow()
  const notOut = notOutNumbers(list, now)
  const later = list.filter((e) => e.number > videoEnd && !notOut.has(e.number))
  const next = later.find((e) => !(skipFiller && (e.filler === 'filler' || e.recap)))
  const after = useQuery({
    enabled: id !== 0 && ep > 0,
    queryKey: ['upnext-after', id, ep],
    queryFn: () =>
      api.get<{
        fromList: boolean
        next?: UpNextItem
        then?: UpNextItem
        noRelease?: { animeId: number; episode: number }
      }>(`/api/upnext/after${query({ id, episode: ep })}`),
    refetchInterval: 2 * 60_000,
  })
  const fromList = after.data?.fromList ? after.data.next : undefined
  const franchise = useFranchise(id)
  const upcoming = next ? undefined : list.find((e) => e.number > videoEnd && notOut.has(e.number))
  const total = detail.data?.episodes ?? 0
  const stillAiring = detail.data?.status === 'RELEASING'
  const onlyFiller = !next && later.length > 0 && !stillAiring
  const lastOne = !upcoming && ((total > 0 && videoEnd >= total) || onlyFiller)
  const finale = !fromList && !next && lastOne
  const undated = !fromList && !next && !upcoming && !finale && list.length > 0 && stillAiring
  const askScore = flag('playback.ask_score') && !detail.data?.score

  const seasons = franchise.data?.seasons ?? []
  const thisSeason = seasons.find((s) => s.id === id)
  const sequel =
    thisSeason &&
    seasons
      .filter((s) => s.ordinal > thisSeason.ordinal && s.status !== 'CANCELLED' && s.listStatus !== 'DROPPED')
      .toSorted((a, b) => a.ordinal - b.ordinal)[0]
  const sequelOut = !!sequel && (sequel.status === 'RELEASING' || sequel.status === 'FINISHED')
  const partway =
    !!sequel &&
    sequel.listStatus !== 'COMPLETED' &&
    sequel.progress > 0 &&
    (!sequel.episodes || sequel.progress < sequel.episodes)
  const sequelList = useEpisodes(finale && partway ? sequel?.id : undefined).data?.items
  const sequelNotOut = notOutNumbers(sequelList ?? [], now)
  const goesOn =
    partway &&
    (sequel.status === 'FINISHED' ||
      !!sequelList?.some((e) => e.number === sequel.progress + 1 && !sequelNotOut.has(e.number)))
  const sequelFrom = goesOn ? sequel.progress + 1 : 1
  const sequelPath = finale && sequelOut ? `/watch/${sequel.id}/${sequelFrom}` : undefined
  const hasNext = !!fromList || !!next || !!sequelPath

  const showTitle = detail.data?.title ?? play.data?.title ?? ''
  showTitleRef.current = showTitle
  const film = thisSeason?.format === 'MOVIE' && total === 1
  const episodeName = current && episodeTitle(current)
  const episodeLabel = film
    ? episodeName || 'Film'
    : [`Episode ${current?.display ?? ep}`, episodeName].filter(Boolean).join(' · ')
  useDocumentTitle(showTitle && !mini ? (film ? showTitle : `${showTitle} · Ep ${current?.display ?? ep}`) : undefined)

  const reportProgress = useCallback(
    (position: number, duration: number, played: number, final: boolean, paused: boolean, still?: boolean, closing?: boolean) => {
      lastPosition.current = { key: `${id}-${ep}`, at: position }
      const body = { animeId: id, episode: ep, position, duration, played, paused, final: final || !!closing, still }
      if (!final) return beacon('/api/progress', body)
      if (!still) noteFinished(id, ep, position, duration)
      void api
        .post<{ watched: boolean }>('/api/progress', body)
        .then((r) => {
          if (r.watched) refreshListState(qc)
          else for (const queryKey of [['continue'], ['history'], ['anime', id], ['episodes', id]]) void qc.invalidateQueries({ queryKey })
        })
        .catch((e: unknown) => {
          const said = e instanceof ApiError ? (e.body as { error?: string; fullDrive?: string } | undefined) : undefined
          if (said?.fullDrive) toast(`Couldn't save your place in this episode. ${said.fullDrive}.`)
          else if (e instanceof ApiError && e.status === 502 && said?.error)
            toast("Couldn't save your place in this episode. Check the free space on the PC.")
        })
    },
    [id, ep, qc],
  )

  const nextPath = fromList
    ? `/watch/${fromList.animeId}/${fromList.episode}`
    : next
      ? `/watch/${id}/${next.number}`
      : sequelPath
  const note = useCallback(
    (event: string, detail: Record<string, unknown>) =>
      beacon('/api/playback/note', { animeId: id, episode: ep, event, detail }),
    [id, ep],
  )
  const revealed = useRevealed()
  const endHides = (animeId: number, number: number, spoiler?: boolean) =>
    !!spoiler &&
    !revealed(animeId, number) &&
    !(effective['display.spoilers'] !== 'unwatched' && animeId === id && number === next?.number)
  const nextAnime = fromList ? fromList.animeId : !next && sequelPath ? sequel!.id : id
  const nextEpisode = fromList ? fromList.episode : next ? next.number : sequelPath ? sequelFrom : undefined
  const [carriedTo, setCarriedTo] = useState('')
  const advance = useCallback(
    (by: string) => {
      if (!nextPath) return
      const video = currentVideo()
      const goingOn = by === 'countdown' || by === 'card' || (!!video && (!video.paused || video.ended))
      setCarriedTo(goingOn ? `${nextAnime}-${nextEpisode}` : '')
      if (by === 'countdown' && nextEpisode) noteAutoStart({ animeId: nextAnime, episode: nextEpisode })
      else noteInput()
      if (by !== 'countdown' && getSleep().kind === 'fired') setSleep({ kind: 'off' })
      note('next', { by, to: nextPath })
      navigate(nextPath)
    },
    [nextPath, navigate, note, nextAnime, nextEpisode],
  )
  const goNext = useCallback((by: 'button' | 'key' | 'media' = 'button') => advance(by), [advance])
  const group = /^\[([^\]]+)\]/.exec(play.data?.title ?? '')?.[1]
  const keptRaw = effective['subtitle.delay']
  const keptDelay = useMemo(() => {
    try {
      const kept = JSON.parse(keptRaw || 'null') as { group?: string; delay?: number } | null
      return kept && group && kept.group === group && typeof kept.delay === 'number' ? kept.delay : undefined
    } catch {
      return undefined
    }
  }, [keptRaw, group])
  const setPrefMutate = setPref.mutate
  const keepDelay = useCallback(
    (delay: number) =>
      setPrefMutate({ animeId: id, key: 'subtitle.delay', value: delay === 0 ? '' : JSON.stringify({ group, delay }) }),
    [id, group, setPrefMutate],
  )
  const setSubLook = useCallback((look: SubLook) => setPrefMutate({ key: 'subtitle.look', value: look }), [setPrefMutate])
  const setSubRaised = useCallback(
    (raised: boolean) => setPrefMutate({ key: 'subtitle.raise', value: String(raised) }),
    [setPrefMutate],
  )
  const previous = list.findLast((e) => e.number < videoStart && !isUnaired(e, now))
  const previousPath = previous ? `/watch/${id}/${previous.number}` : undefined
  const goPrevious = useCallback(() => {
    if (!previousPath) return
    note('previous', { to: previousPath })
    navigate(previousPath)
  }, [previousPath, navigate, note])

  const [streamed, setStreamed] = useState(false)
  useEffect(() => {
    if (stream.data) setStreamed(true)
  }, [stream.data])

  const [endedKey, setEndedKey] = useState<string | null>(null)
  const ended = endedKey === `${id}-${ep}`
  const endedAt = useRef(0)
  const endedNow = useRef(ended)
  endedNow.current = ended
  const leftWifi = choice.card === 'wifi' && !!stream.data && !ended
  const [wifiCardShut, setWifiCardShut] = useState(false)
  if (wifiCardShut && !leftWifi) setWifiCardShut(false)
  const card =
    play.isError && !stream.data
      ? 'release error'
      : stream.isError && !stream.data
        ? 'stream error'
        : fromList
          ? 'up next list'
          : next
            ? 'up next'
            : upcoming
              ? 'airs later'
              : finale
                ? sequelPath
                  ? 'next season'
                  : 'finale'
                : undated
                  ? 'no date yet'
                  : 'none'
  const autoNext = flag('playback.autonext') && (!roomLive || isHost)
  const sleep = useSleep()
  const stillLimit = Number(effective['playback.still_watching'] ?? '3')
  const [asked, setAsked] = useState<{ key: string; run: Unattended[] } | null>(null)
  const askedRun = hasNext && asked?.key === `${id}-${ep}` ? asked.run : null
  const [rateKey, setRateKey] = useState<string | null>(null)
  const [endFor, setEndFor] = useState(epKey)
  if (endFor !== epKey) {
    setEndFor(epKey)
    setEndedKey(null)
    setAsked(null)
    setRateKey(null)
  }
  const rating = ended && rateKey === `${id}-${ep}`
  const [tuning, setTuning] = useState(false)
  const [smoothOpen, setSmoothOpen] = useState(false)
  const windowOpen = picking || inApp || tuning || smoothOpen || avSheet
  const nextMissing =
    !!after.data?.noRelease && after.data.noRelease.animeId === nextAnime && after.data.noRelease.episode === nextEpisode
  const [heldBack, setHeldBack] = useState(false)
  if (ended ? nextMissing && !after.isFetching && !heldBack : heldBack) setHeldBack(ended)
  const counting =
    autoNext &&
    !nextMissing &&
    !heldBack &&
    sleep.kind !== 'fired' &&
    sleep.kind !== 'episode' &&
    !askedRun &&
    !(rating && !mini) &&
    !windowOpen
  const refetchAfter = after.refetch
  const onEnded = useCallback(() => {
    void refetchAfter()
    endedAt.current = Date.now()
    setEndedKey(`${id}-${ep}`)
    if (lastOne && askScore) setRateKey(`${id}-${ep}`)
    void saveNextAfter(id, ep, list.length > 0 ? ((next ?? upcoming)?.number ?? null) : undefined)
    if (getSleep().kind === 'episode') setSleep({ kind: 'fired' })
    const run = unattendedRun()
    if (autoNext && stillLimit > 0 && run.length >= stillLimit) setAsked({ key: `${id}-${ep}`, run })
    note('ended', {
      card,
      next: next?.number ?? 'none',
      list: fromList ? `${fromList.animeId}-${fromList.episode}` : 'none',
      autoNext,
      episodes: list.length,
      unattended: run.length,
    })
  }, [id, ep, card, next, upcoming, fromList, autoNext, stillLimit, list.length, note, lastOne, askScore, refetchAfter])

  useNoteInput()
  const clearEnded = useCallback(
    (by: string) => {
      if (endedNow.current) note('countdown-cleared', { by, afterMs: Date.now() - endedAt.current })
      setEndedKey(null)
      if (by !== 'still-watching') setAsked(null)
    },
    [note],
  )

  const refetchPlay = play.refetch
  const refetchStream = stream.refetch
  const recoverSession = useCallback(async () => {
    const revived = await refetchPlay({ throwOnError: true })
    if (revived.data?.streamUrl !== source) {
      const here = lastPosition.current
      if (here.key === epKey && here.at > 0 && !endedNow.current) setResumeAt({ key: epKey, at: here.at })
      return undefined
    }
    reopening.current = stream.data?.key
    const reopened = await refetchStream({ throwOnError: true })
    return reopened.data?.id
  }, [refetchPlay, refetchStream, source, stream.data?.key, epKey])

  const needsTranscoder =
    stream.error instanceof ApiError && (stream.error.body as { code?: string } | undefined)?.code === 'no-transcoder'
  const setup = useSetup({ enabled: needsTranscoder, refetchInterval: needsTranscoder ? 5000 : false })
  const transcoder = setup.data?.components.find((c) => c.name === 'ffmpeg')?.present
  const lackedTranscoder = useRef(false)
  useEffect(() => {
    if (!needsTranscoder) return
    if (transcoder === false) lackedTranscoder.current = true
    if (!transcoder || !lackedTranscoder.current) return
    const opens = window.setTimeout(() => {
      lackedTranscoder.current = false
      void refetchStream()
    }, 5000)
    return () => window.clearTimeout(opens)
  }, [needsTranscoder, transcoder, refetchStream])

  const opened = stream.data
  const sent = opened?.audio?.[opened.audioTrack ?? 0]
  const copiesMore =
    (!!opened?.plan?.videoCopy && !(opened.video?.codec === 'h264' && (opened.video.bitDepth ?? 8) <= 8)) ||
    (!!opened?.plan?.audioCopy && (sent?.codec ?? 'aac') !== 'aac') ||
    /^(hevc|av1)_/.test(opened?.plan?.videoCodec ?? '')
  const convertInstead = useCallback(() => {
    if (!copiesMore || strict || !source) return false
    if (lastPosition.current.key === epKey) setResumeAt({ key: epKey, at: lastPosition.current.at })
    setConvertAll(source)
    return true
  }, [copiesMore, strict, source, epKey])

  const [keepOriginal, setKeepOriginal] = useState<string | null>(null)
  const lossless = sent?.codec === 'flac' || opened?.plan?.audioCodec === 'flac'
  const bitrate = !lossless && opened?.duration ? ((play.data?.size ?? 0) * 8) / opened.duration : 0
  const lower = lowerStep(choice.step, opened?.video?.height, bitrate)
  const slowLink =
    net.quality === 'auto' && away && !choice.card && keepOriginal !== source && lower
      ? () => {
          reopenHere()
          setStepped({ source: source!, step: lower })
          setNoteClosed(null)
          lowerings.current = { source: source!, count: (lowerings.current.source === source ? lowerings.current.count : 0) + 1 }
        }
      : undefined
  const lowered = stepped && stepped.source === source && !choice.card && streamChoice(net, away).step !== choice.step ? stepped : null
  const steadyLink =
    lowered && net.quality === 'auto' && !inRoom
      ? (line: number, played: number) => {
          if (played < STEADY_SECONDS * 2 ** (lowerings.current.count - 1)) return
          const fileRate = opened?.duration ? ((play.data?.size ?? 0) * 8) / opened.duration : 0
          const higher = higherStep(lowered.step, opened?.video?.height ?? 0, fileRate, line)
          if (!higher) return
          reopenHere()
          setStepped(higher === 'original' ? null : { source: lowered.source, step: higher, up: true })
        }
      : undefined
  const steppedNote = stepped ? `${stepped.source} ${stepped.step}` : ''
  const networkNote =
    choice.card === 'ask' && stream.data && noteClosed !== source ? (
      <NetworkNote
        text={cellular() ? 'Now on mobile data' : 'Now away from home'}
        action="Data saver"
        mini={mini}
        onAction={() => {
          reopenHere()
          setSitting('saver')
        }}
        onClose={() => {
          setNoteClosed(source ?? null)
          setSitting('full')
        }}
      />
    ) : lowered && !lowered.up && noteClosed !== steppedNote ? (
      <NetworkNote
        text={`${lowered.step}p: the connection couldn't keep up`}
        action="Back to original"
        mini={mini}
        passing
        onAction={() => {
          reopenHere()
          setStepped(null)
          setKeepOriginal(source ?? null)
        }}
        onClose={() => setNoteClosed(steppedNote)}
      />
    ) : null

  useEffect(() => {
    const streamId = stream.data?.id
    if (!streamId) return
    const leave = () => void fetchAuthed(`/api/stream/${streamId}`, { method: 'DELETE', keepalive: true }).catch(() => {})
    window.addEventListener('pagehide', leave)
    return () => {
      window.removeEventListener('pagehide', leave)
      void api.del(`/api/stream/${streamId}`).catch(() => {})
    }
  }, [stream.data?.id])

  const bookend =
    effective['playback.skip_keep_bookends'] !== 'false' &&
    (ep === 1 || (detail.data?.status === 'FINISHED' && !!detail.data.episodes && ep === detail.data.episodes))
  const opMode = skipMode(effective['playback.autoskip_op'])
  const edMode = skipMode(effective['playback.autoskip_ed'])
  const skipOp = opMode === 'auto' && !bookend
  const skipEd = edMode === 'auto' && !bookend
  const skipOff = useMemo(() => ({ op: opMode === 'off', ed: edMode === 'off' }), [opMode, edMode])
  const skipRecap = flag('playback.autoskip_recap')
  const skipPreview = flag('playback.autoskip_preview')
  const guest = roomLive && !isHost
  const autoSkip = useMemo(
    () => ({ op: skipOp && !guest, ed: skipEd && !guest, recap: skipRecap && !guest, preview: skipPreview && !guest, chapter: !guest }),
    [skipOp, skipEd, skipRecap, skipPreview, guest],
  )

  const [upscale, setUpscale] = useState<{ enabled?: boolean; mode: string } | null>(null)
  useEffect(() => setUpscale(null), [id, ep])
  const resetSuggest = suggest.reset
  const resetTogether = startTogether.reset
  const resetKeep = keep.reset
  useEffect(() => {
    resetSuggest()
    resetTogether()
    resetKeep()
  }, [id, ep, resetSuggest, resetTogether, resetKeep])

  const [smoothDevice, setSmoothDevice] = useState(deviceSmooth)
  const [smoothEpisode, setSmoothEpisode] = useState<{ enabled?: boolean; rate?: SmoothRate; held?: boolean }>({})
  const [smoothStopped, setSmoothStopped] = useState(false)
  const screenHz = useKnownScreenHz()
  const playingHz = useKnownSourceHz()
  const runningFps = useRunningFps()
  useEffect(() => {
    setSmoothStopped(false)
    setSmoothEpisode({})
  }, [id, ep])
  const smoothOn = smoothEpisode.enabled ?? smoothHere(smoothDevice, flag('playback.smooth'))
  const upscaleRunning = useUpscaleRunning()
  const [smoothRunning, setSmoothRunning] = useState<SmoothState>('off')
  const smoothing = {
    enabled: smoothOn && !smoothStopped,
    held: smoothEpisode.held ?? flag('playback.smooth_held'),
    rate: smoothEpisode.rate ?? asSmoothRate(effective['playback.smooth_rate']),
    onSlow: () => {
      setSmoothStopped(true)
      toast('Smooth motion turned itself off: this device was falling behind.', 'info')
    },
    onState: setSmoothRunning,
  }

  const [deviceChoice, setDeviceChoice] = useState(deviceUpscale)
  const settled = useAutoTier()
  const here = upscaleHere(deviceChoice, flag('playback.anime4k'), settled)
  const steppedTo = here.auto ? settled : null
  const stepDown = () => {
    const next = lowerTier(here.tier)
    stepAutoDown(next)
    toast(
      next === 'off'
        ? 'Anime4K turned itself off: this device was falling behind.'
        : `Anime4K dropped to ${next}: this device was falling behind.`,
      'info',
    )
  }
  const upscaling = {
    enabled: upscale?.enabled ?? here.enabled,
    mode: upscale?.mode ?? effective['playback.anime4k_mode'] ?? 'A',
    tier: here.tier,
    onSlow: here.auto && upscale?.enabled === undefined ? stepDown : undefined,
  }

  const refusal = play.error instanceof ApiError ? (play.error.body as MissingEpisode | undefined) : undefined
  const again = useLookAgain(id, ep, audio ?? undefined, play.errorUpdatedAt, play.isError && !strayed && !!refusal?.notOut)
  const failure: MissingEpisode | undefined = again.ready ? { ready: true } : refusal && { ...refusal, ...again }
  const newWords = again.ready ? `Episode ${ep} is out now.` : again.error

  if (!id || !ep) return <ErrorState error={new Error('Unknown episode')} />

  const playerShown = !strayed && !(play.isError && !streamed) && !(play.isPending && !streamed) && !playingInMpv
  const cover = detail.data?.cover
  const cancelStart = () => {
    if (!mini && !window.location.pathname.startsWith(`/watch/${id}/${ep}`)) return
    const steps = stepsOutOfWatch()
    if (mini) void routerNavigate(`/anime/${id}`)
    else if (steps) void routerNavigate(steps)
    else void routerNavigate(`/anime/${id}`, { replace: true })
  }
  const dataCard = choice.card && (!stream.data || leftWifi) && (
    <MobileDataCard
      card={choice.card}
      mini={mini}
      paused={leftWifi}
      original={play.data?.size}
      saver={stepBytes(SAVER, current?.duration || (current?.runtime ?? (detail.data?.anime?.duration || 24)) * 60)}
      onPlay={(how, remember) => {
        if (remember) setOnMobile(how)
        setSitting(how)
        if (leftWifi) playerControls.current?.carryOn()
      }}
      onCancel={leftWifi ? () => setWifiCardShut(true) : cancelStart}
    />
  )
  const miniNote = stream.data
    ? leftWifi
      ? 'Tap to choose how to play'
      : undefined
    : play.isError || stream.isError
      ? "Couldn't open · tap to see"
      : choice.card
        ? 'Tap to choose how to play'
        : undefined
  const smoothState = playerShown ? smoothRunning : 'on'
  const minutes = episodeLength ? Math.round(episodeLength / 60) : current?.runtime
  const height = opened?.plan?.maxRate ? opened.plan.height : opened?.video?.height
  const shownFacts = playerShown ? facts : {}
  const factLine = [
    minutes ? `${minutes} min` : '',
    shownFacts.audio ? `${shownFacts.audio} audio` : '',
    shownFacts.subtitles === 'off'
      ? 'Subtitles off'
      : shownFacts.subtitles === 'none'
        ? 'No subtitles'
        : shownFacts.subtitles
          ? `${shownFacts.subtitles} subtitles`
          : '',
    height ? `${height}p` : '',
    play.data?.source === 'local' ? 'Local file' : '',
  ]
    .filter(Boolean)
    .join(' · ')

  const sequelTitle = sequel ? sequel.title || sequel.english || sequel.romaji : ''
  const listed = fromList?.animeId === id ? list.find((e) => e.number === fromList.episode) : undefined
  const nextText = fromList
    ? fromList.animeId === id
      ? `Next: Episode ${listed?.display || fromList.episode}`
      : `Up next: ${fromList.title} · Ep ${fromList.episode}`
    : next
      ? `Next: Episode ${next.display || next.number}`
      : sequelPath
        ? `Next: ${sequelTitle} · Ep ${sequelFrom}`
        : undefined
  const previousName = previous ? previous.display || previous.number : 0
  const nextButton = nextText ? (
    <button
      type="button"
      onClick={() => goNext('button')}
      title={`${nextText} (${keyHint('next')})`}
      className={cx(buttonClass('primary'), 'min-w-0 max-sm:min-h-12')}
    >
      {fromList && fromList.animeId !== id && fromList.cover && (
        <img src={fromList.cover} alt="" className="size-6 shrink-0 rounded object-cover" />
      )}
      <span className="truncate">{nextText}</span>
      <span aria-hidden>›</span>
    </button>
  ) : upcoming ? (
    <NotOut label={`Episode ${upcoming.display || upcoming.number} · ${outDay(upcoming.airDate, now)}`}>
      <p className="text-sm text-base-100">
        Episode {upcoming.display || upcoming.number}{' '}
        {upcoming.airDate ? `comes out ${outFull(upcoming.airDate)}, ${relativeTime(upcoming.airDate)}.` : "isn't out yet."}
      </p>
      {!dropped && <p className="mt-1 text-sm text-base-400">Yoru can tell you when it's out, or download it then.</p>}
      <WhenOut animeId={id} dropped={dropped} episode={upcoming.number} alerting={!!detail.data?.notify?.on} wanted={detail.data?.notify?.wanted === upcoming.number} start />
    </NotOut>
  ) : finale && sequel ? (
    <NotOut label={`Next ${partName(sequel.format)} · ${sequel.year ? `coming ${sequel.year}` : 'announced'}`}>
      <SequelLater sequel={sequel} />
    </NotOut>
  ) : null

  const hostDecides = 'The host decides in this room'
  const inPlayerApp = `This show · from the next episode, and only Auto skips in ${play.data?.player === 'vlc' ? 'VLC' : 'mpv'}`
  const scope = (key: string) => (key in overrides ? 'This show' : 'All devices')
  const partMissing = (kind: 'op' | 'ed') =>
    !!skips.data && !skips.data.finding && !skips.data.ranges.some((r) => skipKind(r.kind) === (kind === 'op' ? 'opening' : 'ending'))
  const skipCaption = (kind: 'op' | 'ed') => {
    const mode = kind === 'op' ? opMode : edMode
    if (playingInMpv) return inPlayerApp
    if (guest && mode === 'auto') return hostDecides
    if (mode === 'auto' && bookend) return kind === 'op' ? 'This show · this episode keeps its opening' : 'This show · this episode keeps its ending'
    if (partMissing(kind)) return `This show · no ${kind === 'op' ? 'opening' : 'ending'} times for this episode yet`
    return 'This show'
  }
  const subtitleLanguage = languageName(subLanguages[0]) ?? 'English'
  const audioChoice = (
    <Choices label="Audio">
      {(
        [
          { value: 'sub', label: 'Japanese', caption: `${subtitleLanguage} subtitles` },
          { value: 'dub', label: 'English dub', caption: undefined },
          { value: 'either', label: 'Whichever is ready first', caption: undefined },
        ] as const
      ).map((c) => (
        <ChoiceRow
          key={c.value}
          label={c.label}
          caption={c.caption}
          selected={c.value === wantAudio}
          onClick={() => pickAudio(c.value)}
        />
      ))}
    </Choices>
  )
  const playbackSettings: PlaybackSettings = {
    openings: {
      value: opMode,
      caption: skipCaption('op'),
      onChange: (v) => setPref.mutate({ key: 'playback.autoskip_op', value: v, animeId: id }),
    },
    endings: {
      value: edMode,
      caption: skipCaption('ed'),
      onChange: (v) => setPref.mutate({ key: 'playback.autoskip_ed', value: v, animeId: id }),
    },
    filler: {
      on: skipFiller,
      onChange: (v) => setPref.mutate({ key: 'playback.skip_filler', value: String(v), animeId: id }),
    },
    autoNext: { on: flag('playback.autonext'), caption: guest ? hostDecides : scope('playback.autonext'), onChange: setFlag('playback.autonext') },
    autoplay: { on: flag('playback.autoplay'), caption: scope('playback.autoplay'), onChange: setFlag('playback.autoplay') },
    upscale: playingInMpv
      ? undefined
      : {
          value: !upscaling.enabled
            ? 'Off'
            : playerShown && upscaleRunning === 'failed'
              ? "Couldn't start"
              : playerShown && upscaleRunning === 'unsupported'
                ? 'Not supported here'
                : `On · ${upscaling.mode}`,
          onOpen: () => {
            playerControls.current?.settings(false)
            setAvSheet(false)
            setTuning(true)
          },
        },
    smooth: playingInMpv
      ? undefined
      : {
          value: !smoothOn
            ? 'Off'
            : smoothStopped
              ? 'Off for this episode'
              : {
                  on: `On · ${rateLabel(smoothing.rate, screenHz, playingHz || opened?.video?.fps || 0, runningFps)}`,
                  starting: 'Starting',
                  missing: 'Not ready on the PC',
                  failed: "Couldn't start",
                  unsupported: 'Not supported here',
                  off: 'Paused here',
                }[smoothState],
          onOpen: () => {
            playerControls.current?.settings(false)
            setAvSheet(false)
            setSmoothOpen(true)
          },
        },
  }
  const p = playbackSettings
  const playbackRows = (
    <>
      <SegmentRow label="Skip openings" caption={p.openings.caption} value={p.openings.value} options={SKIP_MODES} onChange={p.openings.onChange} />
      <SegmentRow label="Skip endings" caption={p.endings.caption} value={p.endings.value} options={SKIP_MODES} onChange={p.endings.onChange} />
      <SwitchRow label="Skip filler episodes" caption="This show" on={p.filler.on} onChange={p.filler.onChange} />
      <SwitchRow label="Play next by itself" caption={p.autoNext.caption} on={p.autoNext.on} onChange={p.autoNext.onChange} />
      {!playingInMpv && (
        <SwitchRow label="Start playing when opened" caption={p.autoplay.caption} on={p.autoplay.on} onChange={p.autoplay.onChange} />
      )}
      {p.upscale && (
        <ActionRow label="Sharper picture (Anime4K)" caption={thisDevice} value={p.upscale.value} onClick={p.upscale.onOpen} />
      )}
      {p.smooth && (
        <ActionRow label="Smooth motion" caption={thisDevice} value={p.smooth.value} onClick={p.smooth.onOpen} />
      )}
    </>
  )
  const openAudioSubtitles = () => {
    if (playerShown && playerControls.current) playerControls.current.settings(true)
    else setAvSheet(true)
  }
  const anime4kDialog = (
    <Anime4KDialog
      open={tuning}
      enabled={upscaling.enabled}
      mode={upscaling.mode}
      light={upscaling.tier === 'light'}
      onClose={() => setTuning(false)}
      onChange={setUpscale}
      device={deviceChoice}
      onDevice={(choice) => {
        setDeviceUpscale(choice)
        setDeviceChoice(choice)
        if (choice === 'auto') forgetAutoTier()
        setUpscale((u) => u && { mode: u.mode })
      }}
    />
  )
  const smoothDialog = (
    <SmoothDialog
      open={smoothOpen}
      on={smoothOn}
      held={smoothing.held}
      stopped={smoothStopped}
      onClose={() => setSmoothOpen(false)}
      onChange={(enabled) => {
        if (enabled) forgetSmoothFailure()
        setSmoothEpisode((e) => ({ ...e, enabled }))
        setSmoothStopped(false)
      }}
      onHeld={(held) => setSmoothEpisode((e) => ({ ...e, held }))}
      rate={smoothing.rate}
      onRate={(rate) => setSmoothEpisode((e) => ({ ...e, rate }))}
      device={smoothDevice}
      onDevice={(choice) => {
        forgetSmoothFailure()
        setDeviceSmooth(choice)
        setSmoothDevice(choice)
        setSmoothEpisode((e) => ({ rate: e.rate, held: e.held }))
        setSmoothStopped(false)
      }}
      anime4k={upscaling.enabled ? upscaling.tier : null}
      episodeFps={opened?.video?.fps ?? 0}
      running={smoothState}
    />
  )
  const episodesSection = (
    <section aria-labelledby="watch-episodes">
      <h2 id="watch-episodes" className="mb-2 section-title">
        Episodes
      </h2>
      {list.length > 0 ? (
        <EpisodeList animeId={id} episodes={list} current={ep} compact />
      ) : episodes.isPending ? (
        <Skeleton className="h-80 w-full" />
      ) : episodes.isError ? (
        <ErrorState error={episodes.error} retry={() => void episodes.refetch()} />
      ) : (
        <p className="rounded-lg border border-base-850 p-4 text-sm text-base-500">No episode list available.</p>
      )}
    </section>
  )
  const takeSeat = async (name: string) => {
    if (!together) return
    const own = access.data?.host === true || name.trim() === profile.data?.shown
    const s = await joinRoom(together, name, own ? await avatarForRoom() : undefined)
    session.sit(together, { member: s.member, token: s.token })
  }
  const panelProps: RoomPanelProps = {
    room,
    invite,
    canPick,
    unshared,
    onPickRelease: () => setPicking(true),
    onLeave: leaveTogether,
    onAskAgain: () => takeSeat(roomName.name),
    title: roomState?.animeId === id ? showTitle : undefined,
    onBrowse: () => {
      if (document.fullscreenElement) void document.exitFullscreen().catch(() => {})
      routerNavigate('/search')
    },
    onPlayPick: (pick: RoomPick) => navigate(`/watch/${pick.animeId}/${pick.episode}`),
  }
  const roomStart = (
    <>
      {startTogether.isError && (
        <p className="flex flex-wrap items-center gap-2 text-sm text-red-300">
          {startTogether.error.message}
          {startTogether.error instanceof ApiError && (startTogether.error.body as { needs?: string })?.needs === 'cloudflared' && (
            <TunnelDownload
              onReady={() => {
                startTogether.reset()
                setNaming(true)
              }}
            />
          )}
        </p>
      )}
      {naming && !together && (
        <JoinCard
          host
          title={showTitle}
          name={roomName.name}
          onName={roomName.remember}
          onJoin={(name) => startTogether.mutateAsync(name).catch(() => {}).finally(() => setNaming(false))}
          onCancel={() => {
            openingRoom.current?.abort()
            startTogether.reset()
            setNaming(false)
          }}
        />
      )}
      {together && !seat && (
        <JoinCard
          title={showTitle}
          name={roomName.name}
          onName={roomName.remember}
          onJoin={takeSeat}
          onCancel={dropRoom}
        />
      )}
    </>
  )
  const roomSlot = (
    <>
      {roomStart}
      {seated &&
        (!roomLive ? (
          <RoomPanel {...panelProps} className="rounded-xl" />
        ) : !wide ? (
          <RoomRow room={room} unread={unread} onOpen={() => setSheet(true)} label="Open chat" />
        ) : !pageChat ? (
          <div key="row" data-grow="row">
            <RoomRow room={room} unread={unread} onOpen={() => setPageChat(true)} />
          </div>
        ) : (
          <div key="chat" data-grow="row">
            <RoomPanel
              {...panelProps}
              onHide={() => setPageChat(false)}
              quiet={fullChatShown}
              className="rounded-xl"
              style={{ height: side ? Math.max(playerHeight, 384) : 416 }}
            />
          </div>
        ))}
    </>
  )
  const chatButton = (
    <button
      type="button"
      onClick={() => setFullChat(!fullChat)}
      aria-label={fullChat ? 'Hide chat' : `Show chat${unread ? `, ${unread} new` : ''}`}
      aria-pressed={fullChat}
      title={`${fullChat ? 'Hide chat' : 'Show chat'} (${keyHint('chat')})`}
      className={cx(
        'tap relative grid size-9 place-items-center rounded-md text-white/90 transition-colors hover:bg-white/15 hover:text-white',
        fullChat && 'bg-white/15',
      )}
    >
      <ChatIcon />
      {unread > 0 && !fullChat && (
        <span className="absolute -top-1 -right-1 grid h-4.5 min-w-4.5 place-items-center rounded-full bg-accent-500 px-1 text-[11px] font-semibold text-on-accent">
          {unread > 9 ? '9+' : unread}
        </span>
      )}
    </button>
  )
  const fullExtra = roomLive ? (
    <>
      <button
        type="button"
        onMouseDown={(e) => e.stopPropagation()}
        onTouchStart={(e) => e.stopPropagation()}
        onClick={() => (fullChatShown ? focusComposer() : setQuick((q) => !q))}
        aria-pressed={quick}
        title={`Say something (${keyHint('say')})`}
        className={cx(
          'tap relative h-9 rounded-full px-3 text-sm text-white/90 transition-colors hover:bg-white/15 hover:text-white',
          quick ? 'bg-accent-500 text-on-accent' : 'bg-white/10',
          fullChatShown && '@max-[46rem]/player:hidden',
        )}
      >
        Say something
      </button>
      {chatButton}
    </>
  ) : undefined
  const sayKey = () => {
    if (full) {
      if (fullChatShown) focusComposer()
      else setQuick(true)
      return
    }
    if (focus) setFocusChat(true)
    else if (wide) setPageChat(true)
    else setSheet(true)
    focusComposer()
  }
  const chatKey = () => {
    if (full) setFullChat(!fullChat)
    else if (focus) setFocusChat(!focusChat)
    else if (wide) setPageChat(!pageChat)
    else setSheet(!sheetShown)
  }

  const cancelEnd = () => clearEnded('cancel')
  const keepWatching = () => {
    setAsked(null)
    advance('card')
  }
  const stopHere = () => {
    setAsked(null)
    clearEnded('still-watching')
  }
  const onLeft = mini ? setMiniLeft : undefined
  const hostPicks = roomLive && !canPick
  const sequelName = sequel ? `Next ${partName(sequel.format)}` : ''
  const endCard = !ended ? null : askedRun && hasNext ? (
    <StillWatching
      run={askedRun}
      replayed={list.some((e) => e.number > ep && e.watched) ? id : undefined}
      mini={mini}
      onKeep={keepWatching}
      onStop={stopHere}
    />
  ) : fromList ? (
    <UpNext
      key={`list-${fromList.animeId}-${fromList.episode}`}
      label={nextText ?? `Up next: ${fromList.title}`}
      line={
        fromList.episodeTitle && !endHides(fromList.animeId, fromList.episode, fromList.spoiler)
          ? fromList.episodeTitle
          : 'From your Up next list'
      }
      thumb={
        fromList.animeId !== id
          ? fromList.cover
          : listed?.still && !endHides(id, listed.number, listed.spoiler)
            ? listed.still
            : undefined
      }
      poster={fromList.animeId !== id && !!fromList.cover}
      then={after.data?.then && `Then ${after.data.then.title} · Ep ${after.data.then.episode}`}
      auto={counting}
      stopped={sleep.kind === 'fired' && autoNext}
      missing={nextMissing}
      hostPicks={hostPicks}
      onPlay={advance}
      onCancel={cancelEnd}
      onLeft={onLeft}
    />
  ) : next ? (
    <UpNext
      key={`next-${next.number}`}
      label={`Next: Episode ${next.display || next.number}`}
      line={endHides(id, next.number, next.spoiler) ? undefined : episodeTitle(next)}
      thumb={next.still && !endHides(id, next.number, next.spoiler) ? next.still : undefined}
      auto={counting && !isUnaired(next, endedAt.current)}
      stopped={sleep.kind === 'fired' && autoNext}
      missing={nextMissing}
      hostPicks={hostPicks}
      onPlay={advance}
      onCancel={cancelEnd}
      onLeft={onLeft}
    />
  ) : sequelPath && sequel ? (
    <UpNext
      key={`sequel-${sequel.id}`}
      label={sequelName}
      line={sequel.episodes === 1 ? sequelTitle : `${sequelTitle} · Episode ${sequelFrom}`}
      thumb={sequel.cover ?? undefined}
      poster={!!sequel.cover}
      then={onlyFiller ? 'Only filler is left in this one.' : undefined}
      auto={counting}
      stopped={sleep.kind === 'fired' && autoNext}
      missing={nextMissing}
      hostPicks={hostPicks}
      onPlay={advance}
      onCancel={cancelEnd}
      onLeft={onLeft}
    />
  ) : finale || upcoming || undated ? (
    <EndOfAired
      animeId={id}
      film={thisSeason?.format === 'MOVIE'}
      upcoming={upcoming}
      undated={undated}
      onlyFiller={onlyFiller}
      sequel={finale ? sequel : undefined}
      alerting={!!detail.data?.notify?.on}
      onClose={cancelEnd}
    />
  ) : null
  const endSays = !endCard
    ? ''
    : askedRun
      ? 'The episode ended. Still watching?'
      : hasNext
        ? `${sequelPath && !fromList && !next ? `${sequelName}: ${sequelTitle}` : nextText}.${counting ? ` Plays in ${UP_NEXT_SECONDS} seconds.` : nextMissing ? ' No release found yet.' : ''}`
        : upcoming || undated
          ? "The episode ended. The next one isn't out yet."
          : `${film ? 'The film' : 'The last episode'} ended.`
  const finishedText =
    thisSeason?.format === 'MOVIE' ? 'You finished the film' : total > 1 && !onlyFiller ? `You watched all ${total} episodes` : 'You finished it'
  const miniEnd: MiniEnd | undefined =
    !mini || !endCard
      ? undefined
      : askedRun
        ? {
            text: 'Still watching?',
            line: `Paused after ${askedRun.length} episode${askedRun.length === 1 ? '' : 's'}`,
            play: { label: 'Keep watching', run: keepWatching },
            stop: { label: 'Stop here', run: stopHere },
          }
        : hasNext
          ? {
              text: nextText ?? sequelName,
              line: hostPicks
                ? 'The host picks what plays next.'
                : miniLeft !== null
                  ? `Plays in ${miniLeft} second${miniLeft === 1 ? '' : 's'}`
                  : nextMissing
                    ? 'No release found yet.'
                    : sleep.kind === 'fired' && autoNext
                      ? 'The sleep timer stopped auto next.'
                      : showTitle,
              play: hostPicks ? undefined : { label: 'Play now', run: () => advance('card') },
              stop: { label: miniLeft !== null ? 'Cancel' : 'Dismiss', run: cancelEnd },
            }
          : {
              text: showTitle,
              line: upcoming
                ? `Episode ${upcoming.display || upcoming.number} airs ${upcoming.airDate ? relativeTime(upcoming.airDate) : 'later'}`
                : undated
                  ? 'No date for the next episode yet'
                  : finishedText,
            }

  return (
    <div
      ref={dock.ref}
      onPointerDownCapture={dock.onPointerDownCapture}
      onClickCapture={dock.onClickCapture}
      className={cx(
        focus ? 'fixed inset-0 z-40 overflow-y-auto bg-black' : 'bg-base-950',
        mini &&
          'fixed z-40 w-[22rem] cursor-grab touch-none rounded-xl shadow-2xl ring-1 shadow-black/60 ring-white/10 select-none active:cursor-grabbing max-sm:inset-x-2 max-sm:w-auto',
        mini && DOCK[dock.corner],
        mini && floating && 'hidden',
      )}
    >
      <div
        className={cx(
          !mini && !focus && 'mx-auto w-full max-w-[1600px] px-0 sm:px-6 min-[1800px]:max-w-[2200px]',
          !mini && !focus && !sideways && 'sm:py-4',
          focus && 'flex min-h-full flex-col justify-center',
        )}
      >
        <div
          className={cx(
            !mini && !focus && 'grid grid-cols-[minmax(0,1fr)] gap-4 xl:grid-cols-[minmax(0,1fr)_25rem] 2xl:grid-cols-[minmax(0,1fr)_28rem]',
            docked && 'flex min-h-dvh',
          )}
        >
          <div className={cx('min-w-0', mini && 'max-sm:flex max-sm:items-center', docked && 'flex flex-1 flex-col justify-center')}>
            <div
              ref={playerBox}
              className={cx(
                'relative bg-black',
                mini
                  ? 'rounded-t-xl max-sm:w-36 max-sm:shrink-0 max-sm:rounded-l-xl max-sm:rounded-tr-none'
                  : focus
                    ? 'mx-auto w-full max-w-[calc((100dvh-3.5rem)*16/9)]'
                    : sideways
                      ? 'mx-auto max-w-[calc((100dvh-var(--bar,0rem)-env(safe-area-inset-bottom))*16/9)] sm:rounded-xl'
                      : 'mx-auto max-w-[max(28rem,calc((100dvh-var(--bar,4rem)-2rem)*16/9))] sm:rounded-xl max-sm:sticky max-sm:top-0 max-sm:z-30 max-sm:pt-[env(safe-area-inset-top)]',
              )}
            >
              {strayed ? (
                <StrayCard
                  roomTitle={roomTitle}
                  roomEpisode={roomState?.episode ?? 0}
                  title={showTitle}
                  episode={ep}
                  busy={suggest.isPending}
                  error={suggest.isError ? suggest.error.message : ''}
                  onSuggest={() => suggest.mutate()}
                  onPlay={canPick ? () => setHeldKey('') : undefined}
                  onBack={() => navigate(roomPath)}
                  onLeave={leaveTogether}
                />
              ) : play.isError && !streamed ? (
                <NoRelease
                  message={newWords ?? play.error.message}
                  ready={failure?.ready}
                  animeId={id}
                  episode={ep}
                  notOut={failure?.notOut}
                  unaired={failure?.unaired}
                  code={failure?.code}
                  host={accessKnown.data?.host}
                  notify={detail.data?.notify}
                  dropped={dropped}
                  rawAvailable={!allowRaw && !!failure?.rawAvailable}
                  rawTitle={failure?.rawTitle}
                  onRetry={() => play.refetch()}
                  onPlayHere={() => setBrowserHere(true)}
                  onPlayRaw={() => setAllowRaw(true)}
                  onPick={() => setPicking(true)}
                />
              ) : play.isPending && !streamed ? (
                <div className="relative aspect-video overflow-hidden sm:rounded-xl">
                  <StartingSteps
                    starting={startingNote}
                    backdrop={cover}
                    onPick={() => setPicking(true)}
                    onCancel={cancelStart}
                    onRetry={searchAgain}
                  />
                </div>
              ) : playingInMpv ? (
                <MpvPanel
                  title={showTitle}
                  animeId={id}
                  episode={ep}
                  player={play.data?.player ?? 'mpv'}
                  onMoved={followPlayer}
                  onOpen={() => play.refetch()}
                  onBrowser={() => setBrowserHere(true)}
                />
              ) : (
                <Player
                  stream={stream.data}
                  starting={startingNote}
                  onStartCancel={cancelStart}
                  onStartRetry={searchAgain}
                  startAt={resumeAt?.key === epKey ? resumeAt.at : (play.data?.startAt ?? 0)}
                  skips={skips.data?.ranges ?? []}
                  autoSkip={autoSkip}
                  skipOff={skipOff}
                  onMinimize={!mini && !focus ? onMinimize : undefined}
                  settings={{ audio: audioChoice, playback: playbackSettings }}
                  controls={playerControls}
                  theatre={focus}
                  onTheatre={wide ? toggleFocus : undefined}
                  onFacts={setFacts}
                  nextLabel={nextText}
                  onSkipVote={skips.data?.share ? voteSkip : undefined}
                  onWrongSkip={wrongSkip}
                  skipsFinding={skips.data ? skips.data.finding : skips.isLoading}
                  onAudioPicked={rememberTrack}
                  skipMarks={skipMarks}
                  autoPlay={(flag('playback.autoplay') || (carriedTo === epKey && !ended)) && (!together || isHost) && !(atRoom && !roomState?.playing && room.position() > 1)}
                  subLanguages={subLanguages}
                  withDub={(['signs', 'off', 'same'] as const).find((v) => v === effective['subtitle.with_dub']) ?? 'signs'}
                  keptDelay={keptDelay}
                  onKeepDelay={group ? keepDelay : undefined}
                  subLook={asSubLook(effective['subtitle.look'])}
                  onSubLook={setSubLook}
                  subRaised={flag('subtitle.raise')}
                  onSubRaised={setSubRaised}
                  upscale={upscaling}
                  smooth={smoothing}
                  sound={soundProp}
                  title={showTitle}
                  subtitle={episodeLabel}
                  artwork={cover}
                  onProgress={reportProgress}
                  onEnded={onEnded}
                  onNext={hasNext ? goNext : undefined}
                  onPrevious={previousPath ? goPrevious : undefined}
                  onTVMovedOn={(anime, episode) => navigate(`/watch/${anime}/${episode}`)}
                  onResume={clearEnded}
                  onEndStuck={(detail) => note('end-stuck', detail)}
                  onSessionLost={recoverSession}
                  onUndecodable={convertInstead}
                  onSlowLink={slowLink}
                  onSteadyLink={steadyLink}
                  switching={switching}
                  held={leftWifi ? { card: !wifiCardShut && dataCard, ask: () => setWifiCardShut(false) } : undefined}
                  onPickRelease={() => setPicking(true)}
                  castBurn={flag('cast.burn_subtitles')}
                  mini={mini ? { onExpand: () => routerNavigate(watchHere), idle: !!miniNote } : undefined}
                  aside={
                    roomLive && !mini ? (
                      <RoomPanel {...panelProps} onHide={() => setFullChat(false)} hideIcon="x" quiet={!fullChat} className="h-full border-l border-white/10" />
                    ) : undefined
                  }
                  asideOpen={fullChat}
                  fullExtra={fullExtra}
                  barTaken={full && quick && roomLive}
                  onSay={roomLive ? sayKey : undefined}
                  onChat={roomLive ? chatKey : undefined}
                  together={atRoom}
                  endAsks={ended && !(counting && hasNext) && (!inRoom || isHost) && (!!endCard || rating)}
                  says={endSays}
                  endScreen={endCard && <EndScreen onEscape={askedRun ? undefined : cancelEnd}>{endCard}</EndScreen>}
                  overlay={<>
                    {rating && !mini && (
                      <RateDialog
                        animeId={id}
                        title={showTitle}
                        cover={detail.data?.cover}
                        what={finishedText}
                        onClose={() => setRateKey(null)}
                      />
                    )}
                    {networkNote}
                    {inRoom && <TogetherToasts room={room} on={toasts && !mini && (full ? !fullChatShown : !docked)} big={full} />}
                    {full && quick && roomLive && <QuickSay room={room} onDone={() => setQuick(false)} />}
                    {dataCard && !stream.data && !play.isError ? (
                      dataCard
                    ) : play.isError && !stream.data ? (
                      <NoRelease
                        inPlayer
                        message={newWords ?? play.error.message}
                        ready={failure?.ready}
                        animeId={id}
                        episode={ep}
                        notOut={failure?.notOut}
                        unaired={failure?.unaired}
                        code={failure?.code}
                        host={accessKnown.data?.host}
                        notify={detail.data?.notify}
                        dropped={dropped}
                        rawAvailable={!allowRaw && !!failure?.rawAvailable}
                        rawTitle={failure?.rawTitle}
                        onRetry={() => play.refetch()}
                        onPlayHere={() => setBrowserHere(true)}
                        onPlayRaw={() => setAllowRaw(true)}
                        onPick={() => setPicking(true)}
                      />
                    ) : stream.isError && !stream.data ? (
                      <NoRelease
                        inPlayer
                        message={stream.error.message}
                        animeId={id}
                        needsTranscoder={needsTranscoder}
                        host={accessKnown.data?.host}
                        onRetry={() => stream.refetch()}
                        onPick={() => setPicking(true)}
                      />
                    ) : null}
                    {anime4kDialog}
                    {smoothDialog}
                  </>}
                />
              )}
            </div>

            {!mini && (
            <div
              className={cx(
                focus ? 'mx-auto w-full max-w-[calc((100dvh-3.5rem)*16/9)]' : 'space-y-4 p-3 sm:px-0 sm:pt-4',
              )}
            >
              {focus ? (
                <div className="flex h-14 items-center gap-2 px-4">
                  <p className="min-w-0 flex-1 truncate text-sm font-semibold text-white">
                    {film ? showTitle : `${showTitle} · Episode ${current?.display ?? ep}`}
                  </p>
                  {previous && (
                    <Button onClick={goPrevious} title="The episode before">
                      ‹ Episode {previousName}
                    </Button>
                  )}
                  {nextButton && <div className="grid max-w-[50%] min-w-0">{nextButton}</div>}
                  {seated && !focusChat && (
                    <Button
                      onClick={() => setFocusChat(true)}
                      aria-label={`Show chat${unread ? `, ${unread} new` : ''}`}
                      title={`Show chat (${keyHint('chat')})`}
                    >
                      <ChatIcon />
                      Chat
                      {unread > 0 && (
                        <span className="grid h-5 min-w-5 place-items-center rounded-full bg-accent-500 px-1.5 text-xs font-semibold text-on-accent">
                          {unread > 9 ? '9+' : unread}
                        </span>
                      )}
                    </Button>
                  )}
                  <Button variant="ghost" onClick={() => switchFocus(false)} data-focus-switch title="Back to the whole page (Esc)">
                    Exit focus
                    <kbd className="rounded bg-white/10 px-1.5 py-0.5 font-sans text-xs text-base-300">Esc</kbd>
                  </Button>
                </div>
              ) : (
                <>
                  <div className="flex flex-wrap items-start gap-x-6 gap-y-3">
                    <div className="mr-auto grid min-w-0 gap-0.5">
                      <Link
                        to={`/anime/${id}`}
                        className="group -my-2 flex min-h-11 w-fit max-w-full items-center gap-1 text-sm font-semibold text-accent-300 transition-colors hover:text-accent-200"
                      >
                        <span className="line-clamp-2">{showTitle || 'Series'}</span>
                        <span aria-hidden className="transition-transform group-hover:translate-x-0.5">
                          ›
                        </span>
                      </Link>
                      <h1 className="line-clamp-2 font-display text-xl font-bold tracking-tight text-white sm:text-2xl">
                        {episodeLabel}
                      </h1>
                      {factLine && <p className="text-[13px] text-base-400">{factLine}</p>}
                      {videoNote && <p className="text-[13px] text-base-300">{videoNote}</p>}
                    </div>
                    {wide && (previous || nextButton) && (
                      <div className="flex max-w-full flex-wrap items-center gap-2">
                        {previous && (
                          <Button onClick={goPrevious} title={`The episode before (${keyHint('previous')})`}>
                            ‹ Episode {previousName}
                          </Button>
                        )}
                        {nextButton}
                      </div>
                    )}
                  </div>
                  <Synopsis key={epKey} text={current?.overview} file={play.data?.title} />
                  {!wide && (previous || nextButton) && (
                    <div className="grid grid-cols-3 gap-2">
                      {previous && (
                        <button type="button" onClick={goPrevious} className={cx(buttonClass('secondary'), 'min-h-12')}>
                          ‹ Ep {previousName}
                        </button>
                      )}
                      {nextButton && <div className={cx('grid', previous ? 'col-span-2' : 'col-span-3')}>{nextButton}</div>}
                    </div>
                  )}
                </>
              )}

              {!focus && !side && roomSlot}
              {focus && <div className="space-y-4 px-4 pb-4 empty:hidden">{roomStart}</div>}

              {!focus && (
                <div className="flex flex-wrap items-center gap-2 max-sm:items-stretch max-sm:*:min-w-[calc(25%-0.375rem)] max-sm:*:flex-1">
                  {detail.data ? (
                    <StatusMenu animeId={id} current={detail.data.listStatus} tile />
                  ) : (
                    <button type="button" className={ACTION} disabled>
                      <ActionLabel icon={<Glyph d="M12 5v14M5 12h14" />} long="List" />
                    </button>
                  )}
                  <button type="button" className={ACTION} onClick={() => setPicking(true)}>
                    <ActionLabel icon={<ReleaseGlyph />} long={chosen ? 'Release chosen' : 'Choose release'} short={chosen ? 'Release chosen' : 'Release'} />
                  </button>
                  {held ? (
                    <span className={cx(ACTION, 'pointer-events-none text-emerald-300')}>
                      <ActionLabel icon={<DoneGlyph />} long="Downloaded" />
                    </span>
                  ) : play.data?.source === 'local' || current?.local ? (
                    <span className={cx(ACTION, 'pointer-events-none text-emerald-300')}>
                      <ActionLabel icon={<DoneGlyph />} long="Local file" />
                    </span>
                  ) : queued ? (
                    <Link to="/downloads" className={cx(ACTION, 'text-amber-300')}>
                      <ActionLabel icon={<DownloadGlyph />} long="Queued" />
                    </Link>
                  ) : (
                    <button type="button" className={ACTION} onClick={() => download.mutate()} disabled={download.isPending}>
                      <ActionLabel icon={<DownloadGlyph />} long="Download" />
                    </button>
                  )}
                  {source && (
                    <button type="button" className={ACTION} onClick={() => setInApp(true)}>
                      <ActionLabel icon={<OpenGlyph />} long="Open or save" short="Open" />
                    </button>
                  )}
                  {!playingInMpv && <SaveToDevice animeId={id} episode={ep} className={ACTION} icon={<PhoneGlyph />} />}
                  {!together && !naming && !playingInMpv && play.data?.source !== 'local' && (
                    <button
                      type="button"
                      className={ACTION}
                      onClick={() => {
                        if (!play.data) {
                          toast('Watch together starts once the episode is playing.', 'info')
                          return
                        }
                        if (accessKnown.data && !onHost) {
                          toast('Rooms start on the PC running Yoru. Open this episode there, then join with its link.', 'info')
                          return
                        }
                        startTogether.reset()
                        setNaming(true)
                      }}
                      title="Watch in step with friends who have their own Yoru"
                    >
                      <ActionLabel
                        icon={<TogetherGlyph />}
                        long="Watch together"
                        short="Together"
                        note={play.data ? undefined : 'once playing'}
                      />
                    </button>
                  )}
                  {!playerShown && (
                    <button type="button" className={ACTION} onClick={openAudioSubtitles} aria-haspopup="dialog">
                      <ActionLabel icon={<SubtitlesGlyph />} long="Audio & subtitles" short="Audio & subs" />
                    </button>
                  )}
                  {!playingInMpv &&
                    (wide ? (
                      <button
                        type="button"
                        className={ACTION}
                        onClick={() => switchFocus(true)}
                        data-focus-switch
                        title="Just the player on black; Esc leaves"
                      >
                        <ActionLabel icon={<FocusGlyph />} long="Focus" />
                      </button>
                    ) : (
                      <button
                        type="button"
                        className={ACTION}
                        onClick={() => playerControls.current?.fullscreen()}
                        disabled={!playerShown}
                      >
                        <ActionLabel
                          icon={<FocusGlyph />}
                          long="Full screen"
                          note={playerShown ? undefined : 'once open'}
                        />
                      </button>
                    ))}
                </div>
              )}

              {overBudget && (
                <div
                  role="status"
                  className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2.5 text-sm text-amber-100"
                >
                  <p>
                    This {playing.file === undefined ? 'release' : 'episode'} is {bytes(playing.totalBytes)}, bigger than the {bytes(cache.data!.budget)} cache. It goes
                    once you finish it, unless you keep it.
                  </p>
                  <Button variant="primary" onClick={() => keep.mutate()} disabled={keep.isPending}>
                    Keep this episode
                  </Button>
                  {keep.isError && <p className="w-full text-xs text-red-300">{keep.error.message}</p>}
                </div>
              )}

              {play.data && !overBudget && <NoRoomNote animeId={id} />}

              {steppedTo && (
                <p className="text-xs text-base-400">
                  {steppedTo === 'off'
                    ? 'Anime4K is off for now: this device was falling behind.'
                    : `Anime4K is on ${steppedTo} for now: this device was falling behind.`}
                </p>
              )}
              {smoothOn && smoothStopped && (
                <p className="text-xs text-base-400">Smooth motion turned itself off for this episode: this device was falling behind.</p>
              )}

              {download.isError && (
                <p className="text-xs text-red-300">{download.error.message}</p>
              )}

              {!focus && !side && episodesSection}
            </div>
            )}
            {mini && (
              <MiniBar
                title={showTitle}
                episode={episodeLabel}
                note={miniNote}
                end={miniEnd}
                room={inRoom ? watching : undefined}
                onExpand={() => routerNavigate(watchHere)}
                onClose={() => onClose?.()}
              />
            )}
          </div>

          {!mini && !focus && side && (
            <aside className="space-y-4 pb-8">
              {roomSlot}
              {episodesSection}
            </aside>
          )}
          {docked && (
            <div data-grow="side" className="sticky top-0 h-dvh w-[min(22rem,40vw)] shrink-0">
              <RoomPanel {...panelProps} onHide={() => setFocusChat(false)} hideIcon="right" quiet={fullChatShown} className="h-full border-l border-line" />
            </div>
          )}
        </div>
      </div>

      {sheetShown && (
        <ChatSheet top={sheetTop || playerHeight}>
          <RoomPanel
            {...panelProps}
            onHide={() => setSheet(false)}
            hideIcon="down"
            quiet={fullChatShown}
            className="h-full rounded-t-2xl shadow-panel ring-1 ring-white/10"
          />
        </ChatSheet>
      )}

      {!playerShown && anime4kDialog}
      {!playerShown && smoothDialog}
      <Sheet open={avSheet} onClose={() => setAvSheet(false)} title="Audio & subtitles">
        <div className="-mx-4 sm:-mx-5">
          <PanelGroup title="Audio" note="This show">
            {audioChoice}
          </PanelGroup>
          <PanelGroup title="Subtitles">
            {playerShown && stream.data ? (
              <ActionRow
                label="Tracks, size and look"
                value="In the player"
                onClick={() => {
                  setAvSheet(false)
                  playerControls.current?.settings(true)
                }}
              />
            ) : (
              <p className="px-4 py-2 text-sm text-base-400">
                {playingInMpv
                  ? `${play.data?.player === 'vlc' ? 'VLC' : 'mpv'} shows its own subtitle tracks while it plays.`
                  : "The episode's subtitle tracks, size and look are here once it opens."}
              </p>
            )}
          </PanelGroup>
          <PanelGroup title="Playback">{playbackRows}</PanelGroup>
        </div>
      </Sheet>

      {picking && (
        <ReleasePicker
          animeId={id}
          episode={ep}
          audio={wantAudio}
          current={play.data?.infoHash ?? infoHash}
          onClose={() => setPicking(false)}
          onPick={(hash) => {
            setPicking(false)
            setInfoHash(hash)
            if (hash !== infoHash) return
            if (play.isError) void play.refetch()
            else if (stream.isError) void stream.refetch()
          }}
          onAuto={
            chosen
              ? () => {
                  setPicking(false)
                  backToAutomatic.mutate()
                }
              : undefined
          }
        />
      )}
      {source && <OpenInApp source={source} size={play.data?.size} open={inApp} onClose={() => setInApp(false)} />}
    </div>
  )
}

const CHAT_ROOM = 220

function ChatSheet({ top, children }: { top: number; children: React.ReactNode }) {
  const [keyboard, setKeyboard] = useState(0)
  useEffect(() => {
    const view = window.visualViewport
    if (!view) return
    const place = () =>
      setKeyboard(view.scale === 1 ? Math.max(0, Math.round(window.innerHeight - view.height - view.offsetTop)) : 0)
    const resized = () => {
      if (view.scale === 1 && view.offsetTop > 0) window.scrollTo(window.scrollX, window.scrollY)
      place()
    }
    place()
    view.addEventListener('resize', resized)
    view.addEventListener('scroll', place)
    return () => {
      view.removeEventListener('resize', resized)
      view.removeEventListener('scroll', place)
    }
  }, [])
  const above = keyboard > 0 ? Math.max(0, Math.min(top, window.innerHeight - keyboard - CHAT_ROOM)) : top
  return (
    <div className="fixed inset-x-0 z-50 flex animate-sheet flex-col" style={{ top: above, bottom: keyboard }}>
      {children}
    </div>
  )
}

function Synopsis({ text, file }: { text?: string; file?: string }) {
  const [open, setOpen] = useState(false)
  const words = useRef<HTMLParagraphElement>(null)
  useSmoothHeight(words, open)
  if (!text && !file) return null
  const more = text ? (open ? 'Show less' : 'Show more') : open ? 'Hide release' : 'Release'
  return (
    <div className="text-sm text-base-300">
      {text && <p ref={words} className={cx('leading-relaxed', !open && 'line-clamp-2')}>{text}</p>}
      {open && file && <p data-grow="row" className="mt-1.5 text-xs break-all text-base-400">Release: {file}</p>}
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className="tap relative mt-0.5 text-sm font-semibold text-base-100 transition-colors hover:text-white"
      >
        {more}
      </button>
    </div>
  )
}

function outDay(unix: number | undefined, now: number): string {
  return unix ? `out ${whenLabel(unix, now).replace('Tomorrow', 'tomorrow')}` : 'not out yet'
}

function outFull(unix: number): string {
  const day = new Date(unix * 1000).toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long' })
  return `${day} at ${airTime(unix)}`
}

function NotOut({ label, children }: { label: string; children: React.ReactNode }) {
  const [open, setOpen] = useState(false)
  const anchor = useRef<HTMLButtonElement>(null)
  return (
    <>
      <button
        ref={anchor}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen(true)}
        className={cx(buttonClass('secondary'), 'min-w-0 text-base-300 max-sm:min-h-12')}
      >
        <span className="truncate">{label}</span>
      </button>
      <PopSheet open={open} onClose={() => setOpen(false)} title="Not out yet" anchor={anchor} width={340}>
        <div className="p-2.5 max-sm:px-0">{children}</div>
      </PopSheet>
    </>
  )
}

function useAlertAsked(animeId: number, known = false): boolean {
  const qc = useQueryClient()
  const asked = qc.getQueryData(['alert', animeId]) ?? qc.getQueryData<{ notify?: FollowState }>(['anime', animeId])?.notify?.on
  return (asked ?? known) === true
}

function SequelLater({ sequel }: { sequel: Season }) {
  const alert = useSetNotify(sequel.id)
  const alertsOff = useAlertsOff()
  const told = useAlertAsked(sequel.id, sequel.alerts)
  const name = sequel.title || sequel.english || sequel.romaji
  const refused = alert.data && whyNoAlerts(name, alert.data)
  return (
    <>
      <p className="text-sm text-base-100">
        {name} is {sequel.year ? `coming in ${sequel.year}` : 'announced'}. This was the last episode out so far.
      </p>
      <div className="mt-3 flex flex-wrap items-center gap-2">
        {alertsOff ? (
          <LinkButton to="/settings?tab=Notifications">Alerts are off: turn them on</LinkButton>
        ) : refused ? (
          <p role="status" className="basis-full text-sm text-base-200">
            {refused}
          </p>
        ) : alert.isSuccess || told ? (
          <p role="status" className="text-sm text-base-200">
            You get an alert when it starts.
          </p>
        ) : (
          <Button variant="primary" onClick={() => alert.mutate(true)} disabled={alert.isPending}>
            Tell me when it starts
          </Button>
        )}
        <LinkButton to={`/anime/${sequel.id}`}>Open {name}</LinkButton>
      </div>
      {alert.isError && <p className="mt-2 text-xs text-red-300">{alert.error.message}</p>}
    </>
  )
}

interface PlayStage {
  step?: 'search' | 'files' | 'checking' | 'data' | 'slow' | 'start'
  release?: string
  peers?: number
  bytes?: number
  asked?: boolean
}

function useStartingNote(animeId: number, episode: number, display: number, waiting: boolean, found: boolean, tries: number): Starting {
  const wait = waiting ? `${animeId}:${episode}:${tries}` : ''
  const [count, setCount] = useState({ wait, seconds: 0, attempt: 0 })
  if (count.wait !== wait) setCount({ wait, seconds: 0, attempt: count.attempt + 1 })
  const seconds = count.seconds
  useEffect(() => {
    if (!waiting) return
    const id = window.setInterval(() => setCount((c) => ({ ...c, seconds: c.seconds + 1 })), 1000)
    return () => window.clearInterval(id)
  }, [waiting, animeId, episode])

  const stage = useQuery({
    enabled: waiting,
    queryKey: ['play-stage', animeId, episode, count.attempt],
    queryFn: () => api.get<PlayStage>(`/api/play/stage${query({ id: animeId, episode })}`),
    refetchInterval: 1000,
    gcTime: 0,
  }).data

  const name = `Episode ${display}`
  switch (stage?.step) {
    case 'files':
      return {
        step: 1,
        seconds,
        status: 'Found a release. Asking the people sharing it for its list of files.',
      }
    case 'checking':
      return { step: 1, seconds, status: 'Checking the part already on this computer.' }
    case 'data':
      return {
        step: 1,
        seconds,
        status: stage.peers
          ? `Connected to ${stage.peers} ${stage.peers === 1 ? 'person' : 'people'} sharing this release${
              stage.bytes ? `, ${bytes(stage.bytes)} so far` : ''
            }. This usually takes a few seconds.`
          : stage.asked
            ? 'Looking for people sharing this release. No one has answered yet.'
            : 'Connecting to the people sharing this release.',
      }
    case 'slow':
      return {
        step: 1,
        seconds,
        status: 'This release downloads slower than the episode plays. Checking whether another one is faster.',
      }
    case 'start':
      return {
        step: 2,
        seconds,
        status: 'Reading the start of the episode. A large release on a slow connection can take a few minutes.',
      }
    default:
      if (found) return { step: 2, seconds, status: `Opening ${name}.` }
      return {
        step: 0,
        seconds,
        status:
          seconds < 8
            ? `Checking release sites for ${name}.`
            : 'Still checking release sites. Sites limit how fast we can search, so this can take a minute.',
        stuck: seconds >= 60 ? `Still searching for ${name}` : undefined,
      }
  }
}

const DOCK: Record<Corner, string> = {
  tl: 'top-20 left-4 max-sm:top-[4.5rem]',
  tr: 'top-20 right-4 max-sm:top-[4.5rem]',
  bl: 'bottom-4 left-4 max-sm:bottom-[calc(4.5rem+env(safe-area-inset-bottom))]',
  br: 'right-4 bottom-4 max-sm:bottom-[calc(4.5rem+env(safe-area-inset-bottom))]',
}

interface MiniEnd {
  text: string
  line: string
  play?: { label: string; run: () => void }
  stop?: { label: string; run: () => void }
}

function MiniBar({
  title,
  episode: plain,
  note,
  end,
  room,
  onExpand,
  onClose,
}: {
  title: string
  episode: string
  note?: string
  end?: MiniEnd
  room?: number
  onExpand: () => void
  onClose: () => void
}) {
  const episode = room ? `${plain} · Room, ${room} watching` : plain
  const playing = usePlayingNow()
  const button =
    'tap relative grid size-9 shrink-0 place-items-center rounded-full text-base-200 transition-colors hover:bg-base-800 hover:text-white'
  return (
    <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1 px-3 py-2">
      <button type="button" onClick={onExpand} className="min-w-0 flex-1 text-left">
        <p className={cx('text-sm font-medium text-white', end ? 'line-clamp-2' : 'truncate')}>{end?.text ?? title}</p>
        <p className={cx('text-xs', end ? 'line-clamp-2 text-base-300' : cx('truncate', note ? 'text-amber-300' : 'text-base-400'))}>
          {end?.line ?? note ?? episode}
        </p>
      </button>
      {!end?.stop && (
        <button type="button" onClick={togglePlay} aria-label={playing ? 'Pause' : 'Play'} title={playing ? 'Pause' : 'Play'} className={button}>
          <svg viewBox="0 0 24 24" className="size-5" aria-hidden>
            {playing ? <path d="M7 5h3.5v14H7zM13.5 5H17v14h-3.5z" fill="currentColor" /> : <path d="M8 5.5v13l11-6.5-11-6.5Z" fill="currentColor" />}
          </svg>
        </button>
      )}
      <button type="button" onClick={onExpand} aria-label="Expand the player" title="Expand" className={cx(button, 'max-sm:hidden')}>
        <svg viewBox="0 0 24 24" className="size-5" aria-hidden>
          <path d="M14 4h6v6M10 20H4v-6M20 4l-7 7M4 20l7-7" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </button>
      <button type="button" onClick={onClose} aria-label="Close the player" title="Close" className={button}>
        <svg viewBox="0 0 24 24" className="size-5" aria-hidden>
          <path d="m6 6 12 12M18 6 6 18" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
        </svg>
      </button>
      {end?.stop && (
        <div className="mt-1 flex basis-full flex-wrap gap-2">
          {end.play && (
            <button
              type="button"
              onClick={end.play.run}
              className="tap relative min-h-9 flex-auto rounded-lg bg-white px-2 text-xs font-semibold text-base-950 transition-colors hover:bg-base-100"
            >
              {end.play.label}
            </button>
          )}
          <button
            type="button"
            onClick={end.stop.run}
            className="tap relative min-h-9 flex-auto rounded-lg bg-white/10 px-2 text-xs font-medium text-white transition-colors hover:bg-white/20"
          >
            {end.stop.label}
          </button>
        </div>
      )}
    </div>
  )
}

const DROPPED_NOTE = "This show is on your Dropped list, so Yoru doesn't download it by itself. Move it to another list first."

function WhenOut({
  animeId,
  episode,
  alerting = false,
  wanted = false,
  dropped = false,
  start = false,
}: {
  animeId: number
  episode: number
  alerting?: boolean
  wanted?: boolean
  dropped?: boolean
  start?: boolean
}) {
  const qc = useQueryClient()
  const [asked, setDone] = useState<'notify' | 'want' | null>(null)
  const [refused, setRefused] = useState('')
  const done = asked ?? (wanted ? 'want' : null)
  const notify = useSetNotify(animeId)
  const alertsOff = useAlertsOff()
  const want = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post<FollowState>(`/api/anime/${animeId}/want`, { episode }),
    onSuccess: (state) => {
      applyFollow(qc, animeId, state)
      if (state.wanted === episode) setDone('want')
      else setRefused(DROPPED_NOTE)
    },
  })
  const instead = want.data?.instead ? ` instead of episode ${want.data.instead}` : ''
  const tell = () =>
    notify.mutate(true, {
      onSuccess: (state) => (state.on ? setDone('notify') : setRefused(whyNoAlerts('This show', state) ?? 'Alerts for this show are still off.')),
    })
  const pending = notify.isPending || want.isPending
  const failed = notify.error ?? want.error
  if (done) {
    return (
      <p role="status" className={cx('text-sm text-base-200', start ? 'mt-3' : 'mt-4')}>
        {done === 'notify'
          ? 'You get an alert when it is out.'
          : alertsOff || !(want.data?.on ?? alerting)
            ? `Episode ${episode} downloads when it is out${instead}.`
            : `Episode ${episode} downloads when it is out${instead}, and you get an alert.`}
      </p>
    )
  }
  return (
    <div className={cx('flex flex-wrap items-center gap-2', start ? 'mt-3 justify-start' : 'mt-4 justify-center')}>
      {alertsOff ? (
        <LinkButton to="/settings?tab=Notifications">Alerts are off: turn them on</LinkButton>
      ) : alerting ? (
        <p className="basis-full text-sm text-base-300">Alerts are on for this show.</p>
      ) : (
        <Button variant="primary" onClick={tell} disabled={pending}>
          Tell me when it's out
        </Button>
      )}
      {dropped ? (
        <p className="basis-full text-sm text-base-300">{DROPPED_NOTE}</p>
      ) : (
        <Button variant={alertsOff ? 'primary' : 'secondary'} onClick={() => want.mutate()} disabled={pending}>
          Download it when it's out
        </Button>
      )}
      {refused && !(dropped && refused === DROPPED_NOTE) && (
        <p role="status" className="basis-full text-sm text-base-300">
          {refused}
        </p>
      )}
      {failed && <p className="basis-full text-xs text-red-300">{failed.message}</p>}
    </div>
  )
}

function NoRelease({
  message,
  ready,
  animeId,
  episode,
  notOut,
  unaired,
  code,
  host,
  notify,
  dropped,
  rawAvailable,
  rawTitle,
  inPlayer,
  needsTranscoder,
  onRetry,
  onPlayHere,
  onPlayRaw,
  onPick,
}: {
  message: string
  ready?: boolean
  animeId: number
  episode?: number
  notOut?: boolean
  unaired?: boolean
  code?: string
  host?: boolean
  onPlayHere?: () => void
  notify?: FollowState
  dropped?: boolean
  rawAvailable?: boolean
  rawTitle?: string
  inPlayer?: boolean
  needsTranscoder?: boolean
  onRetry: () => void
  onPlayRaw?: () => void
  onPick: () => void
}) {
  const elsewhere =
    host !== false
      ? ''
      : needsTranscoder
        ? 'Install it on the computer Yoru runs on.'
        : code === 'no-sites'
          ? 'Add one on the computer Yoru runs on.'
          : ''
  return (
    <div
      className={cx(
        'grid place-items-center overflow-y-auto overscroll-contain p-6 text-center max-sm:p-3',
        inPlayer ? 'absolute inset-0 z-30 animate-fade-in bg-black/90' : 'aspect-video',
      )}
    >
      <div className="max-w-lg">
        <p role="alert" className="text-sm text-base-200">{message.charAt(0).toUpperCase() + message.slice(1)}</p>

        {rawAvailable && (
          <div className="mt-4 rounded-lg border border-base-800 bg-base-900/60 p-3 text-left">
            <p className="text-xs text-base-400">
              A raw broadcast is seeding now. It has no subtitles.
            </p>
            {rawTitle && (
              <p className="mt-1 line-clamp-2 font-mono text-xs text-base-500">{rawTitle}</p>
            )}
            <button
              onClick={onPlayRaw}
              className={cx(buttonClass(), 'mt-2')}
            >
              Watch the raw anyway
            </button>
          </div>
        )}

        {notOut && episode ? (
          <>
            <WhenOut animeId={animeId} episode={episode} alerting={notify?.on} wanted={notify?.wanted === episode} dropped={dropped} />
            <p className="mt-3 text-xs text-base-400">Yoru looks again every few minutes while this page is open.</p>
          </>
        ) : null}

        {elsewhere && <p className="mt-2 text-sm text-base-300">{elsewhere}</p>}
        <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
          {elsewhere ? (
            <Button variant="primary" onClick={onRetry}>
              Try again
            </Button>
          ) : needsTranscoder ? (
            <>
              <LinkButton to="/setup?step=essentials" variant="primary">Install the transcoder</LinkButton>
              <LinkButton to="/settings?tab=Playback" variant="ghost">Player settings</LinkButton>
            </>
          ) : code === 'no-sites' && host ? (
            <>
              <LinkButton to="/settings?tab=Downloads" variant="primary">Add a release site</LinkButton>
              <Button onClick={onRetry}>Try again</Button>
            </>
          ) : code === 'player-failed' ? (
            <>
              <Button variant="primary" onClick={onPlayHere}>Play here instead</Button>
              <LinkButton to="/settings?tab=Playback">Change player</LinkButton>
              <Button onClick={onRetry}>Try again</Button>
            </>
          ) : (
            <>
              <Button variant={unaired ? 'secondary' : 'primary'} onClick={onRetry}>
                {ready ? 'Play' : 'Try again'}
              </Button>
              <Button onClick={onPick}>Try another release</Button>
              <LinkButton to={`/anime/${animeId}`}>Other episodes</LinkButton>
              {!unaired && <LinkButton to="/settings?tab=Downloads" variant="ghost">Quality settings</LinkButton>}
            </>
          )}
        </div>
      </div>
    </div>
  )
}

function MpvPanel({
  title,
  animeId,
  episode,
  player,
  onMoved,
  onOpen,
  onBrowser,
}: {
  title: string
  animeId: number
  episode: number
  player: string
  onMoved: (animeId: number, episode: number) => void
  onOpen: () => Promise<unknown>
  onBrowser: () => void
}) {
  const stop = useMutation({ mutationFn: () => api.post('/api/stop', { animeId, episode }) })
  const toBrowser = useMutation({ mutationFn: () => api.post('/api/stop', { animeId, episode }), onSuccess: onBrowser })
  const qc = useQueryClient()
  const now = useQuery({
    queryKey: ['player-external', animeId, episode],
    queryFn: () =>
      api.get<{
        animeId?: number
        episode?: number
        title?: string
        failed?: string
        running?: boolean
        next?: boolean
        shown?: boolean
      }>('/api/player/external'),
    staleTime: 0,
    gcTime: 0,
    refetchInterval: (q) => (stop.isSuccess && q.state.data?.running === false ? false : 5000),
  })
  const shown = now.data?.animeId ? now.data : undefined
  const closed = stop.isSuccess || (now.data?.running === false && !now.data.next)
  const place = now.data && `${now.data.animeId}-${now.data.episode}-${now.data.running}`
  const lastPlace = useRef(place)
  useEffect(() => {
    if (lastPlace.current && lastPlace.current !== place) refreshListState(qc)
    lastPlace.current = place
  }, [place, qc])
  const here = !shown || (shown.animeId === animeId && shown.episode === episode)
  const movedTo = !here && shown.shown ? `${shown.animeId}-${shown.episode}` : ''
  const follow = useEffectEvent(() => {
    if (shown?.animeId && shown.episode) onMoved(shown.animeId, shown.episode)
  })
  useEffect(() => {
    if (movedTo) follow()
  }, [movedTo])
  const reopen = useMutation({
    mutationFn: onOpen,
    onSuccess: () => {
      stop.reset()
      return now.refetch()
    },
  })
  const name = player === 'vlc' ? 'VLC' : 'mpv'

  return (
    <div className="grid aspect-video place-items-center bg-base-900 p-6 text-center">
      <div>
        <p className="text-sm font-medium text-base-100">{closed ? `${name} was closed` : `Playing in ${name}`}</p>
        <p className="mt-1 max-w-md truncate text-xs text-base-500">
          Episode {shown?.episode ?? episode} · {shown && shown.animeId !== animeId ? shown.title : title}
        </p>
        {now.data?.failed && <p className="mt-1 max-w-md text-xs text-red-300">{now.data.failed}</p>}
        <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
          {closed && here ? (
            <button onClick={() => reopen.mutate()} disabled={reopen.isPending} className={buttonClass()}>
              {reopen.isPending ? 'Opening…' : `Open in ${name} again`}
            </button>
          ) : (
            <button
              onClick={() => stop.mutate()}
              disabled={stop.isPending || closed}
              className={buttonClass()}
            >
              {closed ? 'Stopped' : 'Stop'}
            </button>
          )}
          {here && (
            <button onClick={() => toBrowser.mutate()} disabled={toBrowser.isPending} className={buttonClass('ghost')}>
              Play here instead
            </button>
          )}
          <Link
            to="/settings?tab=Playback"
            className="rounded-md px-3 py-1.5 text-sm text-base-400 hover:text-base-100"
          >
            Change player
          </Link>
        </div>
      </div>
    </div>
  )
}

const UP_NEXT_SECONDS = 5

function UpNext({
  label,
  line,
  thumb,
  poster = false,
  then,
  auto: counting,
  stopped,
  missing,
  hostPicks,
  onPlay,
  onCancel,
  onLeft,
}: {
  label: string
  line?: string
  thumb?: string
  poster?: boolean
  then?: string
  auto: boolean
  stopped?: boolean
  missing?: boolean
  hostPicks?: boolean
  onPlay: (by: 'countdown' | 'card') => void
  onCancel: () => void
  onLeft?: (left: number | null) => void
}) {
  const box = useRef<HTMLDivElement>(null)
  const size = useCardSize(box)
  const auto = counting
  const [left, setLeft] = useState(UP_NEXT_SECONDS)
  const [wasAuto, setWasAuto] = useState(auto)
  if (auto !== wasAuto) {
    setWasAuto(auto)
    if (auto) setLeft(UP_NEXT_SECONDS)
  }
  useEffect(() => {
    if (!auto) return
    if (left <= 0) {
      onPlay('countdown')
      return
    }
    const id = window.setTimeout(() => setLeft((n) => n - 1), 1000)
    return () => window.clearTimeout(id)
  }, [auto, left, onPlay])
  useEffect(() => {
    onLeft?.(auto ? left : null)
    return () => onLeft?.(null)
  }, [auto, left, onLeft])

  const roomy = size !== 'md'
  const ring = auto && <CountdownRing left={left} total={UP_NEXT_SECONDS} size={size} />
  const buttons = (
    <div className={cx('flex items-center', size === '2xl' ? 'mt-7 gap-4' : roomy ? 'mt-5 gap-3' : 'mt-4 gap-2')}>
      {!hostPicks && (
        <button
          onClick={() => onPlay('card')}
          aria-keyshortcuts={keyHint('next')}
          className={cx('flex-1 rounded-xl bg-white px-4 font-semibold text-base-950 transition-colors hover:bg-base-100', endButtonText[size])}
        >
          Play now
          {roomy && <kbd aria-hidden className={cx(upNextKey, 'text-base-500')}>{keyHint('next')}</kbd>}
        </button>
      )}
      <button
        onClick={onCancel}
        aria-keyshortcuts="Escape"
        className={cx('flex-1 rounded-xl bg-white/10 px-4 font-medium text-white transition-colors hover:bg-white/20', endButtonText[size])}
      >
        {auto ? 'Cancel' : 'Dismiss'}
        {roomy && <kbd aria-hidden className={cx(upNextKey, 'text-white/50')}>Esc</kbd>}
      </button>
    </div>
  )

  return (
    <div
      ref={box}
      role="region"
      aria-label="Up next"
      className={cx(
        'w-full animate-rise rounded-sheet bg-base-950/90 shadow-2xl shadow-black/60 ring-1 ring-white/10',
        upNextCard[size],
      )}
    >
      <div className={cx('flex', upNextGap[size])}>
        {roomy && (
          <div
            className={cx(
              'relative shrink-0 self-center overflow-hidden rounded-xl bg-base-800 ring-1 ring-white/10',
              poster ? cx('aspect-[2/3]', upNextPoster[size]) : cx('aspect-video', upNextStill[size]),
            )}
          >
            {thumb ? (
              <img src={thumb} alt="" className="size-full object-cover" />
            ) : (
              !ring && (
                <svg viewBox="0 0 24 24" className="absolute inset-0 m-auto size-10 text-base-500" fill="currentColor" aria-hidden>
                  <path d="M8 5.5v13l11-6.5z" />
                </svg>
              )
            )}
            {ring && <div className="absolute inset-0 grid place-items-center bg-black/40">{ring}</div>}
          </div>
        )}
        <div className="flex min-w-0 flex-1 flex-col justify-center">
          <p className={cx('truncate font-semibold text-white', upNextTitle[size])}>{label}</p>
          {line && (
            <p className={cx('mt-1 text-base-300', roomy ? 'line-clamp-2' : 'truncate', upNextLine[size])}>
              {line}
            </p>
          )}
          {then && <p className={cx('mt-1 truncate text-base-400', size === '2xl' ? 'text-base' : 'text-sm')}>{then}</p>}
          {missing && <p className={cx('mt-1 text-base-400', size === '2xl' ? 'text-base' : 'text-sm')}>No release found yet.</p>}
          {stopped && <p className={cx('mt-1 text-base-400', size === '2xl' ? 'text-base' : 'text-sm')}>The sleep timer stopped auto next.</p>}
          {hostPicks && <p className={cx('mt-1 text-base-400', size === '2xl' ? 'text-base' : 'text-sm')}>The host picks what plays next.</p>}
          {roomy && buttons}
        </div>
        {!roomy && ring}
      </div>
      {!roomy && buttons}
    </div>
  )
}

const upNextKey = 'ml-2 font-sans text-[0.8em] font-medium pointer-coarse:hidden'
const upNextCard: Record<CardSize, string> = {
  md: 'max-w-[24rem] p-4',
  lg: 'max-w-[37rem] p-5',
  xl: 'max-w-[46rem] p-6',
  '2xl': 'max-w-[62rem] p-8',
}
const upNextGap: Record<CardSize, string> = { md: 'items-center gap-3', lg: 'gap-5', xl: 'gap-6', '2xl': 'gap-8' }
const upNextPoster: Record<CardSize, string> = { md: 'h-[135px]', lg: 'h-[135px]', xl: 'h-[180px]', '2xl': 'h-[252px]' }
const upNextStill: Record<CardSize, string> = { md: 'w-60', lg: 'w-60', xl: 'w-80', '2xl': 'w-[28rem]' }
const upNextTitle: Record<CardSize, string> = { md: 'text-base', lg: 'text-xl', xl: 'text-2xl', '2xl': 'text-3xl' }
const upNextLine: Record<CardSize, string> = { md: 'text-sm', lg: 'text-base', xl: 'text-lg', '2xl': 'text-xl' }
const endTitleText: Record<CardSize, string> = { md: 'text-base', lg: 'text-lg', xl: 'text-xl', '2xl': 'text-2xl' }
const endLineText: Record<CardSize, string> = { md: 'text-sm', lg: 'text-[15px]', xl: 'text-base', '2xl': 'text-lg' }
const endButtonText: Record<CardSize, string> = {
  md: 'min-h-11 text-sm',
  lg: 'min-h-11 text-[15px]',
  xl: 'min-h-12 text-base',
  '2xl': 'min-h-14 text-lg',
}
const endCardWidth: Record<CardSize, string> = {
  md: 'max-w-[24rem] p-3',
  lg: 'max-w-[30rem] p-4',
  xl: 'max-w-[34rem] p-5',
  '2xl': 'max-w-[44rem] p-7',
}
const ringBox: Record<CardSize, string> = { md: 'size-11', lg: 'size-12', xl: 'size-14', '2xl': 'size-20' }
const ringNumber: Record<CardSize, string> = { md: 'text-sm', lg: 'text-sm', xl: 'text-lg', '2xl': 'text-2xl' }

function endCardClass(size: CardSize) {
  return cx(
    'w-full animate-rise rounded-sheet bg-base-950/90 shadow-2xl shadow-black/60 ring-1 ring-white/10',
    endCardWidth[size],
  )
}

function EndScreen({ onEscape, children }: { onEscape?: () => void; children: React.ReactNode }) {
  const layer = useRef<HTMLDivElement>(null)
  useEscapeLayer(
    !!onEscape,
    () => onEscape?.(),
    () =>
      !layer.current ||
      layer.current.getClientRects().length === 0 ||
      !!document.querySelector('[role="menu"], [role="listbox"], [data-portal-menu]'),
  )
  return (
    <div
      ref={layer}
      data-end-screen
      className="absolute inset-0 animate-fade-in overflow-y-auto overscroll-contain bg-black/70 scrollbar-thin @max-[44rem]/player:z-20"
    >
      <div className="grid min-h-full place-items-center p-3 sm:p-4 @min-[44rem]/player:pb-24">{children}</div>
    </div>
  )
}

function CountdownRing({ left, total, size }: { left: number; total: number; size: CardSize }) {
  const r = 15
  const around = 2 * Math.PI * r
  return (
    <span
      role="timer"
      aria-label={`Plays in ${left} seconds`}
      className={cx('relative grid shrink-0 place-items-center', ringBox[size])}
    >
      <svg viewBox="0 0 36 36" className="absolute inset-0 size-full -rotate-90" aria-hidden>
        <circle cx="18" cy="18" r={r} fill="none" stroke="rgb(255 255 255 / 0.15)" strokeWidth="3" />
        <circle
          cx="18"
          cy="18"
          r={r}
          fill="none"
          stroke="var(--color-accent-400)"
          strokeWidth="3"
          strokeLinecap="round"
          strokeDasharray={around}
          strokeDashoffset={around * (1 - left / total)}
          className="transition-[stroke-dashoffset] duration-1000 ease-linear"
        />
      </svg>
      <span className={cx('font-semibold text-white tabular-nums', ringNumber[size])}>{left}</span>
    </span>
  )
}

function EndOfAired({
  animeId,
  film = false,
  upcoming,
  undated = false,
  onlyFiller = false,
  sequel,
  alerting,
  onClose,
}: {
  animeId: number
  film?: boolean
  upcoming?: Episode
  undated?: boolean
  onlyFiller?: boolean
  sequel?: Season
  alerting: boolean
  onClose: () => void
}) {
  const qc = useQueryClient()
  const box = useRef<HTMLDivElement>(null)
  const size = useCardSize(box)
  const more = !!upcoming || undated
  const alertFor = more ? animeId : sequel?.id
  const alert = useSetNotify(alertFor ?? 0)
  const told = useAlertAsked(alertFor ?? 0, !more && sequel?.alerts)
  const refused = alert.data && whyNoAlerts('This show', alert.data)
  const alertsOff = useAlertsOff()
  const plan = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post('/api/status', { animeId: sequel!.id, status: 'PLANNING' }),
    onSuccess: () => refreshListState(qc),
  })
  const theEnd = !more && !sequel
  const cardButton = cx('rounded-xl px-4', endButtonText[size])
  const recs = useRecommendations(theEnd ? animeId : undefined)
  const failed = [alert, plan].find((m) => m.isError)?.error
  const finaleName = film ? 'End of the film' : 'Season finale'

  return (
    <div ref={box} role="dialog" aria-label={more ? 'Next episode' : finaleName} className={endCardClass(size)}>
      <p className={cx('font-semibold text-base-400', size === 'md' ? 'text-[13px]' : size === '2xl' ? 'text-base' : 'text-sm')}>
        {more ? 'Up next' : sequel ? finaleName : 'The end'}
      </p>
      <p className={cx('mt-0.5 font-semibold text-white', endTitleText[size])}>
        {upcoming
          ? `Episode ${upcoming.display || upcoming.number} airs ${upcoming.airDate ? relativeTime(upcoming.airDate) : 'later'}`
          : undated
            ? 'No date for the next episode yet'
            : sequel
              ? `${sequel.title || sequel.english || sequel.romaji} · ${sequel.year ? `coming ${sequel.year}` : 'announced'}`
              : film
                ? "You've seen it all."
                : onlyFiller
                  ? 'Only filler is left.'
                  : "You've seen every episode."}
      </p>
      {onlyFiller && sequel && !more && <p className={cx('mt-0.5 text-base-300', endLineText[size])}>Only filler is left in this one.</p>}

      <div className={cx('flex flex-wrap items-center gap-2', size === 'md' ? 'mt-3' : 'mt-4')}>
        {sequel && !more && !sequel.onList && (
          <button
            onClick={() => plan.mutate()}
            disabled={plan.isPending || plan.isSuccess}
            className={cx(cardButton, 'bg-white font-semibold text-base-950 hover:bg-base-100 disabled:opacity-60')}
          >
            {plan.isSuccess ? 'In Plan to watch' : 'Add to Plan to watch'}
          </button>
        )}
        {alertFor && alertsOff ? (
          <LinkButton to="/settings?tab=Notifications" className={cardButton}>Alerts are off: turn them on</LinkButton>
        ) : alertFor && more && alerting ? (
          <span className="text-xs text-base-400">Alerts are on for this show.</span>
        ) : refused ? (
          <span role="status" className="basis-full text-xs text-base-300">
            {refused}
          </span>
        ) : (
          alertFor && (
            <button
              onClick={() => alert.mutate(true)}
              disabled={alert.isPending || alert.isSuccess || told}
              className={cx(cardButton, 'bg-base-800 text-base-100 hover:bg-base-700 disabled:opacity-60')}
            >
              {alert.isSuccess || told ? "You'll get an alert" : more ? "Tell me when it's out" : 'Tell me when it starts'}
            </button>
          )
        )}
        <button onClick={onClose} className={cx(cardButton, 'text-base-300 hover:bg-base-800 hover:text-white')}>
          Dismiss
        </button>
      </div>

      {theEnd && newToYou(recs.data?.items ?? [], 3).length > 0 && (
        <div className="mt-3 border-t border-base-800 pt-2">
          <p className="text-xs text-base-400">More like this</p>
          <div className="mt-1.5 grid grid-cols-3 gap-2">
            {newToYou(recs.data?.items ?? [], 3).slice(0, 3).map((r) => (
              <Link key={r.id} to={`/anime/${r.id}`} className="group min-w-0">
                <img
                  src={r.cover ?? r.thumb}
                  alt=""
                  loading="lazy"
                  className="aspect-2/3 w-full rounded-md object-cover ring-1 ring-white/10 transition-transform group-hover:scale-[1.03]"
                />
                <p className="mt-1 line-clamp-1 text-xs text-base-300 group-hover:text-white">{r.title}</p>
              </Link>
            ))}
          </div>
        </div>
      )}
      {failed && <p className="mt-2 text-xs text-red-300">{failed.message}</p>}
    </div>
  )
}

function StillWatching({
  run,
  replayed,
  mini,
  onKeep,
  onStop,
}: {
  run: Unattended[]
  replayed?: number
  mini: boolean
  onKeep: () => void
  onStop: () => void
}) {
  const qc = useQueryClient()
  const tracked = !!useTrackerNames()?.length
  const box = useRef<HTMLDivElement>(null)
  const keep = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    const at = document.activeElement
    const player = box.current?.closest('[data-end-screen]')?.parentElement
    const free = !at || at === document.body || at.tagName === 'MAIN' || !!player?.contains(at)
    if (!mini && free) keep.current?.focus({ preventScroll: true })
  }, [mini])
  const size = useCardSize(box)
  const marked = run.filter((e) => e.animeId !== replayed)
  const firsts = [...new Map(marked.map((e) => [e.animeId, e])).keys()].map((animeId) => {
    const episodes = marked.filter((e) => e.animeId === animeId).map((e) => e.episode)
    return { animeId, episode: Math.min(...episodes), through: Math.max(...episodes) }
  })
  const unmark = useMutation({
    meta: { inline: true },
    mutationFn: () => Promise.all(firsts.map((e) => api.post('/api/watched', { ...e, watched: false }))),
    onSuccess: () => refreshListState(qc),
  })
  const one = firsts.length === 1
  const span = one ? `${firsts[0].episode}${marked.length > 1 ? `–${firsts[0].through}` : ''}` : ''
  const unmarkLabel = one ? `Unmark episode${marked.length > 1 ? 's' : ''} ${span}` : `Unmark these ${marked.length}`

  return (
    <div ref={box} role="dialog" aria-label="Still watching?" className={endCardClass(size)}>
      <p className={cx('font-semibold text-white', endTitleText[size])}>Still watching?</p>
      <p className={cx('mt-0.5 text-base-300', endLineText[size])}>
        Paused after {run.length} episode{run.length === 1 ? '' : 's'} in a row with no one touching anything.
      </p>
      <div className={cx('flex items-center gap-2', size === 'md' ? 'mt-3' : 'mt-4')}>
        <button
          ref={keep}
          onClick={onKeep}
          className={cx('flex-1 rounded-xl bg-white px-4 font-semibold text-base-950 transition-colors hover:bg-base-100', endButtonText[size])}
        >
          Keep watching
        </button>
        <button
          onClick={onStop}
          className={cx('flex-1 rounded-xl bg-white/10 px-4 font-medium text-white transition-colors hover:bg-white/20', endButtonText[size])}
        >
          Stop here
        </button>
      </div>
      {marked.length > 0 && <div className="mt-3 border-t border-base-800 pt-2">
        {unmark.isSuccess ? (
          <p className="text-xs text-base-400">{tracked ? 'Unmarked, and your tracker is told.' : 'Unmarked.'}</p>
        ) : (
          <button
            onClick={() => unmark.mutate()}
            disabled={unmark.isPending}
            className={cx(button, '-mx-3 text-xs text-base-400 hover:bg-base-800 hover:text-white disabled:opacity-50')}
          >
            {unmark.isPending ? 'Unmarking…' : `Didn't see them? ${unmarkLabel}`}
          </button>
        )}
        {unmark.isError && <p className="text-xs text-red-300">{unmark.error.message}</p>}
      </div>}
    </div>
  )
}

const ACTION =
  'press relative flex h-10 min-w-0 shrink-0 items-center justify-center gap-2 rounded-xl bg-base-800 px-3.5 text-sm font-medium text-base-100 transition-colors hover:bg-base-750 disabled:opacity-50 max-sm:h-auto max-sm:min-h-16 max-sm:flex-col max-sm:gap-1 max-sm:px-1 max-sm:py-2 max-sm:text-xs'

function ActionLabel({ icon, long, short, note }: { icon: React.ReactNode; long: string; short?: string; note?: string }) {
  return (
    <>
      {icon}
      <span className="max-sm:hidden">{long}</span>
      <span className="leading-tight sm:hidden">{short ?? long}</span>
      {note && <span className="text-xs font-normal text-base-400 max-sm:-mt-1">{note}</span>}
    </>
  )
}

function Glyph({ d }: { d: string }) {
  return (
    <svg viewBox="0 0 24 24" className="size-4 shrink-0 max-sm:size-5" aria-hidden>
      <path d={d} fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}

const ReleaseGlyph = () => <Glyph d="M4 6h16M4 12h16M4 18h10" />
const DownloadGlyph = () => <Glyph d="M12 4v11m0 0 4-4m-4 4-4-4M5 19h14" />
const DoneGlyph = () => <Glyph d="m5 13 4 4L19 7" />
const OpenGlyph = () => <Glyph d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5" />
const PhoneGlyph = () => <Glyph d="M8 3h8a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1ZM12 8v6m0 0 2.5-2.5M12 14l-2.5-2.5M11 18h2" />
const TogetherGlyph = () => <Glyph d="M9 11a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM3 19c0-3 2.7-5 6-5s6 2 6 5M16 5.2a3 3 0 0 1 0 5.6M18 14.4c1.8.7 3 2.3 3 4.6" />
const FocusGlyph = () => <Glyph d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" />
const SubtitlesGlyph = () => <Glyph d="M5 5h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2ZM7 15h4M13 15h4M7 11h10" />

function TunnelDownload({ onReady }: { onReady: () => void }) {
  const qc = useQueryClient()
  const [startedAt, setStartedAt] = useState(0)
  const setup = useSetup({
    refetchInterval: (q) => {
      const p = q.state.data?.progress?.find((x) => x.component === 'cloudflared')
      return partMoving(p) || (!p && q.state.dataUpdatedAt < startedAt) ? 1000 : false
    },
  })
  const get = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post('/api/setup/install/cloudflared'),
    onSuccess: () => {
      setStartedAt(Date.now())
      void qc.invalidateQueries({ queryKey: ['setup'] })
    },
  })
  const p = setup.data?.progress?.find((x) => x.component === 'cloudflared')
  const present = !!setup.data?.components.find((c) => c.name === 'cloudflared')?.present
  if (present || (startedAt && p?.stage === 'done')) {
    return (
      <Button size="sm" variant="primary" onClick={onReady}>
        Ready: start the room
      </Button>
    )
  }
  const why = get.isError && <span className="basis-full text-xs">{get.error.message}</span>
  if (p?.stage === 'failed') {
    return (
      <>
        <Button size="sm" onClick={() => get.mutate()} disabled={get.isPending}>
          Download failed. Try again
        </Button>
        {why || (p.error && <span className="basis-full text-xs break-words">{p.error}</span>)}
      </>
    )
  }
  if (partMoving(p) || (!p && setup.dataUpdatedAt < startedAt)) {
    return (
      <span className="text-xs text-base-300 tabular-nums">
        {p && p.total > 0 ? `Downloading ${Math.round((p.bytes / p.total) * 100)}%` : 'Downloading…'}
      </span>
    )
  }
  return (
    <>
      <Button size="sm" onClick={() => get.mutate()} disabled={get.isPending}>
        Download (52 MB)
      </Button>
      {why}
    </>
  )
}
