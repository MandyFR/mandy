import { render } from '@testing-library/svelte'
import { afterEach, expect, test, vi } from 'vitest'
import Scene from './Scene.svelte'

const props = { page: 'play' as const, animate: true, dim: false, introing: false }
const agent = (text: string) => vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(text)

afterEach(() => vi.restoreAllMocks())

test('PLAY has its video on Windows', () => {
  agent('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36')
  const { container } = render(Scene, props)
  expect(container.querySelector('video')).not.toBeNull()
  expect(container.querySelector('.poster')).toBeNull()
})

test('PLAY has a still picture and no video on Linux, dimmed while the game runs', async () => {
  agent('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15')
  const { container, rerender } = render(Scene, props)
  expect(container.querySelector('video')).toBeNull()
  const poster = container.querySelector<HTMLElement>('.poster')
  expect(poster?.style.backgroundImage).toContain('05-beach-poster')
  await rerender({ dim: true })
  expect(poster?.classList.contains('dim')).toBe(true)
})
