import { useCallback, useEffect, useState } from 'react'

type AirPlayVideo = HTMLVideoElement & {
  webkitShowPlaybackTargetPicker?: () => void
  webkitCurrentPlaybackTargetIsWireless?: boolean
}

export const airplayHere = () => 'WebKitPlaybackTargetAvailabilityEvent' in window

export function useAirPlay(video: AirPlayVideo | null) {
  const [available, setAvailable] = useState(false)
  const [active, setActive] = useState(false)
  useEffect(() => {
    if (!video || !airplayHere()) return
    const onAvailable = (e: Event) => setAvailable((e as Event & { availability?: string }).availability === 'available')
    const onWireless = () => setActive(!!video.webkitCurrentPlaybackTargetIsWireless)
    video.addEventListener('webkitplaybacktargetavailabilitychanged', onAvailable)
    video.addEventListener('webkitcurrentplaybacktargetiswirelesschanged', onWireless)
    onWireless()
    return () => {
      video.removeEventListener('webkitplaybacktargetavailabilitychanged', onAvailable)
      video.removeEventListener('webkitcurrentplaybacktargetiswirelesschanged', onWireless)
    }
  }, [video])
  const pick = useCallback(() => video?.webkitShowPlaybackTargetPicker?.(), [video])
  return { available, active, pick }
}
