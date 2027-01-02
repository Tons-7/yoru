import { api } from './api'
import { appleTouchDevice, runningInstalled } from './install'
import { DESKTOP_NOTIFY_KEY, desktopNotifyWanted } from './notifications'
import { writeKey } from './storage'

export type PushState = 'on' | 'off' | 'denied' | 'insecure' | 'install' | 'unsupported'

const supported = () => 'serviceWorker' in navigator && 'PushManager' in window

export async function pushState(): Promise<PushState> {
  if (!window.isSecureContext) return 'insecure'
  if (appleTouchDevice() && !runningInstalled()) return 'install'
  if (!supported() || typeof Notification === 'undefined') return 'unsupported'
  if (Notification.permission === 'denied') return 'denied'
  const sub = await subscription()
  return sub ? 'on' : 'off'
}

export function watchPermission(changed: () => void): () => void {
  const watching = new AbortController()
  void navigator.permissions
    ?.query({ name: 'notifications' })
    .then((status) => status.addEventListener('change', changed, { signal: watching.signal }))
    .catch(() => {})
  return () => watching.abort()
}

async function subscription(): Promise<PushSubscription | null> {
  const reg = await navigator.serviceWorker.getRegistration()
  return (await reg?.pushManager.getSubscription()) ?? null
}

export function registerWorker(): Promise<ServiceWorkerRegistration> | undefined {
  if (!window.isSecureContext || !('serviceWorker' in navigator)) return undefined
  return navigator.serviceWorker.register('/sw.js')
}

function keyBytes(key: string): Uint8Array<ArrayBuffer> {
  const padded = key.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (key.length % 4)) % 4)
  return Uint8Array.from(atob(padded), (c) => c.charCodeAt(0))
}

const sameKey = (a: ArrayBuffer | null | undefined, b: Uint8Array) =>
  !!a && a.byteLength === b.byteLength && new Uint8Array(a).every((v, i) => v === b[i])

export async function enablePush(): Promise<void> {
  const reg = supported() ? await registerWorker() : undefined
  if (!reg) throw new Error('This browser cannot get alerts with Yoru closed')
  await navigator.serviceWorker.ready
  const { publicKey } = await api.get<{ publicKey: string }>('/api/push')
  const key = keyBytes(publicKey)
  let sub = await reg.pushManager.getSubscription()
  if (sub && !sameKey(sub.options.applicationServerKey, key)) {
    await sub.unsubscribe()
    sub = null
  }
  sub ??= await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key })
  await api.post('/api/push/subscribe', sub.toJSON())
}

export async function resyncPush(): Promise<void> {
  const state = await pushState()
  const lost = state === 'off' && desktopNotifyWanted() && Notification.permission === 'granted'
  if (state === 'on' || lost) await enablePush()
}

export async function disablePush(): Promise<void> {
  const sub = await subscription()
  if (!sub) return
  await api.post('/api/push/unsubscribe', { endpoint: sub.endpoint }).catch(() => {})
  await sub.unsubscribe()
}

export async function testPush(): Promise<void> {
  const sub = await subscription()
  if (!sub) throw new Error('Alerts are off on this device')
  await api.post('/api/push/test', { endpoint: sub.endpoint })
}

export type Refusal = 'insecure' | 'closed' | 'denied'

export const REFUSAL: Record<Refusal, string> = {
  insecure: "This browser only allows alerts on Yoru's secure (https) address. It's set up on the computer Yoru runs on, in Settings › Phones and TVs.",
  closed: "The browser's question was closed. Try again and choose Allow.",
  denied: '',
}

export const alertsNeedHttps = () =>
  !window.isSecureContext && (typeof Notification === 'undefined' || Notification.permission === 'denied')

export async function askToNotify(): Promise<Refusal | null> {
  if (alertsNeedHttps()) return 'insecure'
  if (typeof Notification === 'undefined' || Notification.permission === 'granted') return null
  const answer = await Notification.requestPermission()
  if (answer === 'granted') return null
  if (!window.isSecureContext) return 'insecure'
  return answer === 'denied' ? 'denied' : 'closed'
}

export async function setDeviceAlerts(next: boolean): Promise<Refusal | null> {
  const refused = next ? await askToNotify() : null
  if (refused) return refused
  writeKey(DESKTOP_NOTIFY_KEY, next ? '1' : '0')
  const state = await pushState()
  const can = state === 'on' || state === 'off'
  if (next && can) await enablePush()
  if (!next && can) await disablePush()
  return null
}
