import { render, screen } from '@testing-library/svelte'
import { afterEach, describe, expect, test, vi } from 'vitest'
import PageTitle from './PageTitle.svelte'

/** jsdom has no Web Animations: each test that needs one puts a spy in its place, removed after. */
function stubAnimate(): ReturnType<typeof vi.fn> {
  const animate = vi.fn()
  Object.defineProperty(Element.prototype, 'animate', { configurable: true, writable: true, value: animate })
  return animate
}

afterEach(() => {
  Reflect.deleteProperty(Element.prototype, 'animate')
})

describe('PageTitle', () => {
  test('each word sits in its own mask; the heading still reads as the whole title', () => {
    render(PageTitle, { text: 'PC Setup', animate: false })
    const heading = screen.getByRole('heading', { level: 2, name: 'PC Setup' })
    expect([...heading.querySelectorAll('.w > span')].map((w) => w.textContent)).toEqual(['PC', 'Setup'])
  })

  test('with motion on, the words rise from below on arrival: 860 ms, the first after 60 ms, then 80 ms apart', () => {
    const animate = stubAnimate()
    render(PageTitle, { text: 'PC Setup', animate: true })
    expect(animate).toHaveBeenCalledTimes(2)
    expect(animate.mock.calls[0]?.[0]).toEqual([{ transform: 'translateY(110%)' }, { transform: 'none' }])
    expect(animate.mock.calls[0]?.[1]).toMatchObject({ duration: 860, fill: 'backwards' })
    expect(animate.mock.calls.map((call) => (call[1] as KeyframeAnimationOptions).delay)).toEqual([60, 140])
  })

  test('with motion off the title is simply there', () => {
    const animate = stubAnimate()
    render(PageTitle, { text: 'PC Setup', animate: false })
    expect(animate).not.toHaveBeenCalled()
  })

  test('the words rise only when the page arrives: not again for a new title (a language change) or when motion resumes', async () => {
    const animate = stubAnimate()
    const { rerender } = render(PageTitle, { text: 'PC Setup', animate: true })
    expect(animate).toHaveBeenCalledTimes(2)
    await rerender({ text: 'Configuration du PC', animate: true })
    expect(screen.getByRole('heading', { level: 2, name: 'Configuration du PC' })).toBeInTheDocument()
    // Motion pauses (the window idle or unfocused), then comes back.
    await rerender({ text: 'Configuration du PC', animate: false })
    await rerender({ text: 'Configuration du PC', animate: true })
    expect(animate).toHaveBeenCalledTimes(2)
  })

  test('without Web Animations (no animate on the element) the title is simply there, and nothing throws', () => {
    expect(Element.prototype.animate).toBeUndefined()
    expect(() => render(PageTitle, { text: 'PC Setup', animate: true })).not.toThrow()
    expect(screen.getByRole('heading', { level: 2, name: 'PC Setup' })).toBeInTheDocument()
  })
})
