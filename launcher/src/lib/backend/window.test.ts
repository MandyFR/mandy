import { afterEach, expect, test, vi } from 'vitest'
import { createWindowControls } from './window'

/** The Tauri window `getCurrentWindow()` gives, with only the calls these tests look at. */
const tauriWindow = vi.hoisted(() => ({
  isFocused: vi.fn<() => Promise<boolean>>(),
  onFocusChanged: vi.fn<(h: (event: { payload: boolean }) => void) => Promise<() => void>>(),
}))
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => tauriWindow }))

afterEach(() => vi.restoreAllMocks())

test('isFocused asks the Tauri window, not the page (WebView2 says it has focus behind another app)', async () => {
  vi.spyOn(document, 'hasFocus').mockReturnValue(true)
  tauriWindow.isFocused.mockResolvedValue(false)
  await expect(createWindowControls().isFocused()).resolves.toBe(false)
  expect(tauriWindow.isFocused).toHaveBeenCalledOnce()
})

test('onFocusChanged hands over the focus each Tauri event carries, and its unlisten', async () => {
  const unlisten = vi.fn()
  let fire: ((event: { payload: boolean }) => void) | undefined
  tauriWindow.onFocusChanged.mockImplementation((h) => {
    fire = h
    return Promise.resolve(unlisten)
  })
  const seen: boolean[] = []
  const off = await createWindowControls().onFocusChanged((focused) => seen.push(focused))
  fire?.({ payload: false })
  fire?.({ payload: true })
  expect(seen).toEqual([false, true])
  off()
  expect(unlisten).toHaveBeenCalledOnce()
})
