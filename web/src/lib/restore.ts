import { useState } from 'react'
import { useMutation } from '@tanstack/react-query'
import { api } from './api'
import type { SetupState } from './queries'
import { onceBack } from './reach'
import { stepPath } from './setupGuide'

export function useRestoreBackup(open: () => void) {
  const [picked, setPicked] = useState<File | null>(null)
  const [restarting, setRestarting] = useState(false)
  const restore = useMutation({
    meta: { inline: true },
    mutationFn: (file: File) => api.upload<{ restart: boolean }>('/api/backup/full', file),
    onSuccess: async (res) => {
      setPicked(null)
      if (!res.restart) return
      setRestarting(true)
      await onceBack()
      const parts = await api.get<SetupState>('/api/setup').then((s) => s.components, () => [])
      if (parts.some((c) => c.name === 'ffmpeg' && !c.present)) window.location.assign(stepPath('essentials'))
      else open()
    },
  })
  return { picked, setPicked, restarting, restore }
}
