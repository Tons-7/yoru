export const canHide = (page) =>
  page.addInitScript(() => {
    let away = false
    const held = new Map()
    const holdBack = (target, ask, cancel) => {
      const asks = target[ask]
      const cancels = target[cancel]
      target[ask] = function (run) {
        const id = asks.call(this, (...told) => {
          if (away) held.set(`${ask}${id}`, () => this[ask](run))
          else run(...told)
        })
        return id
      }
      target[cancel] = function (id) {
        held.delete(`${ask}${id}`)
        cancels.call(this, id)
      }
    }
    holdBack(window, 'requestAnimationFrame', 'cancelAnimationFrame')
    holdBack(HTMLVideoElement.prototype, 'requestVideoFrameCallback', 'cancelVideoFrameCallback')
    Object.defineProperty(document, 'visibilityState', { get: () => (away ? 'hidden' : 'visible') })
    Object.defineProperty(document, 'hidden', { get: () => away })
    window.__hide = (on) => {
      away = on
      document.dispatchEvent(new Event('visibilitychange', { bubbles: true }))
      if (on) return
      const waiting = [...held.values()]
      held.clear()
      for (const again of waiting) again()
    }
  })

export const hideTab = (page, on) => page.evaluate((away) => window.__hide(away), on)
