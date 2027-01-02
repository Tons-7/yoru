const shown = new WeakMap<HTMLVideoElement, { time: number; at: number }>()
const asked = new Map<number, number>()
let count = 0

function request(this: HTMLVideoElement, tell: VideoFrameRequestCallback) {
  const handle = ++count
  const look = (now: number) => {
    const time = this.currentTime
    const last = shown.get(this)
    const old = last?.time === time && last.at !== now
    if (this.readyState < HTMLMediaElement.HAVE_CURRENT_DATA || old) {
      asked.set(handle, requestAnimationFrame(look))
      return
    }
    shown.set(this, { time, at: now })
    asked.delete(handle)
    tell(now, {
      presentationTime: now,
      expectedDisplayTime: now,
      mediaTime: time,
      width: this.videoWidth,
      height: this.videoHeight,
      presentedFrames: this.getVideoPlaybackQuality?.().totalVideoFrames ?? 0,
    })
  }
  asked.set(handle, requestAnimationFrame(look))
  return handle
}

function cancel(handle: number) {
  cancelAnimationFrame(asked.get(handle) ?? 0)
  asked.delete(handle)
}

if (typeof HTMLVideoElement !== 'undefined' && !('requestVideoFrameCallback' in HTMLVideoElement.prototype)) {
  Object.assign(HTMLVideoElement.prototype, { requestVideoFrameCallback: request, cancelVideoFrameCallback: cancel })
}

export {}
