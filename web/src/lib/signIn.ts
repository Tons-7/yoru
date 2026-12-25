import { useSearchParams } from 'react-router-dom'
import type { Tracker } from './api'

export function useSignInProblem(tracker: Tracker): string | null {
  const [params] = useSearchParams()
  if (params.get('failed') !== tracker.provider || (tracker.connected && !tracker.reconnect)) return null
  switch (params.get('why')) {
    case 'declined':
      return `Yoru wasn't allowed on ${tracker.name}. Connect again and press Allow.`
    case 'expired':
      return 'That sign-in ran out before it finished. Connect again.'
    default:
      return `${tracker.name} refused the sign-in. Check that the keys are right, then connect again.`
  }
}
