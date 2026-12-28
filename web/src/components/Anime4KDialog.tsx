import { useCallback } from 'react'
import { cx } from '../lib/format'
import { useUpscaleRunning, webgpuAvailable, type DeviceUpscale } from '../player/anime4k'
import { noWebGPU } from '../player/smooth'
import { ANIME4K_MODES } from '../lib/anime4k'
import { arrowFocus } from '../lib/arrowFocus'
import { CloseButton, Segmented, SwitchTrack } from './ui'
import { useDismiss, useModalFocus } from '../lib/hooks'

const DEVICE_CHOICES: ReadonlyArray<{ value: DeviceUpscale; label: string }> = [
  { value: 'auto', label: 'Auto' },
  { value: 'off', label: 'Off' },
  { value: 'light', label: 'Light' },
  { value: 'balanced', label: 'Balanced' },
  { value: 'full', label: 'Full' },
]

const DEVICE_HINTS: Record<DeviceUpscale, string> = {
  auto: 'Follows Settings on a computer and steps down if it falls behind; off on phones and tablets.',
  off: 'Never on this device.',
  light: 'Sharpens, and enlarges on screens bigger than the video. Cheapest; for phones and weak graphics.',
  balanced: 'The medium networks: about a quarter of the work of Full.',
  full: 'The very large networks. For a dedicated graphics card.',
}

export function Anime4KDialog({
  open,
  enabled,
  mode,
  light,
  onClose,
  onChange,
  device,
  onDevice,
}: {
  open: boolean
  enabled: boolean
  mode: string
  light: boolean
  onClose: () => void
  onChange: (next: { enabled: boolean; mode: string }) => void
  device: DeviceUpscale
  onDevice: (choice: DeviceUpscale) => void
}) {
  const close = useCallback(() => onClose(), [onClose])
  const panel = useDismiss<HTMLDivElement>(close, open)
  useModalFocus(panel, open)
  const running = useUpscaleRunning()

  if (!open) return null

  const known = ANIME4K_MODES.some((option) => option.id === mode)
  const problem = !enabled ? '' : !webgpuAvailable() ? noWebGPU() : running === 'failed' ? "Couldn't run on this device." : ''

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center p-4">
      <div className="absolute inset-0 animate-fade-in bg-black/70 backdrop-blur-sm" />

      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-label="Sharper picture (Anime4K)"
        className="animate-fade-in relative max-h-[85dvh] w-full max-w-lg overflow-y-auto rounded-xl border border-base-800 bg-base-900 p-4 shadow-2xl scrollbar-thin"
      >
        <div className="mb-3 flex items-start justify-between gap-4">
          <div>
            <h2 className="text-base font-semibold text-white">Sharper picture (Anime4K)</h2>
            <p className="mt-0.5 text-xs text-base-500">
              Upscaling for this episode only. Your saved default is not changed.
            </p>
          </div>
          <CloseButton onClick={close} />
        </div>

        <button
          role="switch"
          aria-checked={enabled}
          aria-label="Anime4K upscaling"
          onClick={() => onChange({ enabled: !enabled, mode })}
          className={cx(
            'mb-3 flex w-full items-center justify-between gap-3 rounded-lg border px-3 py-2.5 text-sm transition-colors',
            enabled
              ? 'border-accent-500/50 bg-accent-500/10 text-white'
              : 'border-base-800 bg-base-950/40 text-base-300 hover:bg-base-850',
          )}
        >
          <span className="min-w-0 text-left">
            <span className="block font-medium">{enabled ? 'On' : 'Off'}</span>
            {problem && <span className="mt-0.5 block text-xs leading-snug text-base-500">{problem}</span>}
          </span>
          <SwitchTrack on={enabled} />
        </button>

        {light && <p className="mb-1.5 text-xs text-base-400">Modes need Balanced or Full.</p>}
        <div
          role="radiogroup"
          aria-label="Upscaling mode"
          onKeyDown={arrowFocus}
          className={cx('space-y-1.5 transition-opacity', (!enabled || light) && 'opacity-60')}
        >
          {ANIME4K_MODES.map((option, i) => (
            <button
              key={option.id}
              role="radio"
              aria-checked={mode === option.id}
              tabIndex={mode === option.id || (i === 0 && !known) ? 0 : -1}
              onClick={() => onChange({ enabled: true, mode: option.id })}
              className={cx(
                'block w-full rounded-lg border px-3 py-2 text-left transition-colors',
                mode === option.id
                  ? 'border-accent-500/50 bg-accent-500/10'
                  : 'border-base-850 hover:bg-base-850',
              )}
            >
              <span
                className={cx(
                  'text-sm font-medium',
                  mode === option.id ? 'text-accent-300' : 'text-base-100',
                )}
              >
                {option.title}
              </span>
              <span className="mt-0.5 block text-xs leading-snug text-base-500">{option.hint}</span>
            </button>
          ))}
        </div>

        <div className="mt-3 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-base-850 px-3 py-2.5">
          <div className="min-w-0 flex-1 basis-40">
            <p className="text-sm text-base-200">On this device</p>
            <p className="text-xs text-base-500">{DEVICE_HINTS[device]}</p>
          </div>
          <Segmented size="sm" label="On this device" value={device} onChange={onDevice} options={DEVICE_CHOICES} />
        </div>
      </div>
    </div>
  )
}
