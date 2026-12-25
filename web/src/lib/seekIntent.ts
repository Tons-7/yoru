const meant = new WeakMap<HTMLMediaElement, number>()
const followed = new WeakMap<HTMLMediaElement, number>()

export function jump(video: HTMLMediaElement, to: number) {
  followed.delete(video)
  meant.set(video, performance.now())
  video.currentTime = to
}

export function follow(video: HTMLMediaElement, to: number) {
  followed.set(video, performance.now())
  video.currentTime = to
}

const systemControls = (video: HTMLMediaElement) =>
  (video as HTMLMediaElement & { webkitDisplayingFullscreen?: boolean }).webkitDisplayingFullscreen === true

const recent = (at?: number) => performance.now() - (at ?? -Infinity) < 1000

export function jumpMeant(video: HTMLMediaElement) {
  const following = recent(followed.get(video))
  followed.delete(video)
  return !following && (systemControls(video) || recent(meant.get(video)))
}
