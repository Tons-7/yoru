import { useEffect, useState } from 'react'
import { useNavigate, useSearchParams } from 'react-router-dom'
import { api, ApiError } from '../lib/api'
import { showLink } from '../lib/showLink'
import { findRoom, parseTogether } from '../lib/together'
import { Button, LinkButton, Spinner } from '../components/ui'

export function Open() {
  const [params] = useSearchParams()
  const navigate = useNavigate()
  const shared = ['url', 'text', 'title'].map((k) => params.get(k) ?? '').join(' ').trim()
  const words = ['text', 'title']
    .map((k) => params.get(k) ?? '')
    .join(' ')
    .replace(/https?:\/\/\S+/g, '')
    .trim()
  const [problem, setProblem] = useState('')
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    setProblem('')
    const together = parseTogether(shared)
    if (together) {
      let cancelled = false
      findRoom(together)
        .then(({ state }) => {
          if (cancelled) return
          const q = new URLSearchParams({ together: together.href, ...(state.infoHash ? { hash: state.infoHash } : {}) })
          navigate(`/watch/${state.animeId}/${state.episode}?${q}`, { replace: true })
        })
        .catch((e: Error) => !cancelled && setProblem(e.message))
      return () => {
        cancelled = true
      }
    }
    const link = showLink(shared)
    if (!link) {
      if (words || !shared) navigate(words ? `/browse?q=${encodeURIComponent(words)}` : '/', { replace: true })
      return
    }
    if (link.site === 'anilist') {
      navigate(`/anime/${link.id}`, { replace: true })
      return
    }
    let cancelled = false
    api
      .get<{ id: number }>(`/api/anime/from-mal?id=${link.id}`)
      .then(({ id }) => !cancelled && navigate(`/anime/${id}`, { replace: true }))
      .catch((e: Error) => {
        if (cancelled) return
        if (e instanceof ApiError && e.status === 404) navigate(`/anime/-${link.id}`, { replace: true })
        else setProblem(e.message)
      })
    return () => {
      cancelled = true
    }
  }, [shared, words, navigate, attempt])

  const room = !!parseTogether(shared)
  const unknown = !!shared && !words && !room && !showLink(shared)
  const stopped = unknown || !!problem

  return (
    <div className="mx-auto max-w-md py-16 text-center">
      <h1 className="sr-only">Open a link</h1>
      <div role="status">
        {stopped ? (
          <p className="text-base-200">{unknown ? "Yoru can't open this link." : problem}</p>
        ) : (
          <>
            <Spinner className="mx-auto size-8" />
            <p className="mt-3 text-sm text-base-400">{room ? 'Looking for the room…' : 'Opening the show…'}</p>
          </>
        )}
      </div>
      {stopped && (
        <div className="mt-4 flex justify-center gap-2">
          {!unknown && <Button onClick={() => setAttempt((n) => n + 1)}>Try again</Button>}
          <LinkButton to="/">Go to Home</LinkButton>
        </div>
      )}
    </div>
  )
}
