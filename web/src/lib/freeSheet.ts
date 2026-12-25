import { useSearchParams } from 'react-router-dom'

export function useFreeSheet(): [boolean, (on: boolean) => void] {
  const [params, setParams] = useSearchParams()
  const open = params.get('free') === '1'
  const set = (on: boolean) => {
    if (on === open) return
    const next = new URLSearchParams(params)
    if (on) next.set('free', '1')
    else next.delete('free')
    setParams(next, { replace: true })
  }
  return [open, set]
}
