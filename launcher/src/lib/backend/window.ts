import { getCurrentWindow } from '@tauri-apps/api/window'
import type { Unlisten } from './events'

export interface WindowControls {
  minimize(): Promise<void>
  /** Brings a minimised window back and gives it the focus (after a game that minimised it ends). */
  restore(): Promise<void>
  toggleMaximize(): Promise<void>
  close(): Promise<void>
  startDragging(): Promise<void>
  isMaximized(): Promise<boolean>
  isMinimized(): Promise<boolean>
  onResized(h: () => void): Promise<Unlisten>
  /**
   * Whether the window has the focus, as Tauri knows it (WebView2 in the exe says `document.hasFocus()` true while
   * another application is in front, and minimised it still says `visibilityState` visible). On Windows it reads tao's
   * own window flag, which likely disagrees with WebView2's focus when wry has moved the focus into it: the motion budget
   * asks the backend's `window_is_foreground` at start and uses this only when that fails (`createMotionEnv`).
   */
  isFocused(): Promise<boolean>
  /** Each time the window gains (true) or loses (false) the focus (on Windows: WebView2's own focus events). */
  onFocusChanged(h: (focused: boolean) => void): Promise<Unlisten>
}

/** The Tauri window of this webview, looked up at each call so nothing runs before the app asks. */
export function createWindowControls(): WindowControls {
  return {
    minimize: () => getCurrentWindow().minimize(),
    restore: async () => {
      const win = getCurrentWindow()
      await win.unminimize()
      await win.setFocus()
    },
    toggleMaximize: () => getCurrentWindow().toggleMaximize(),
    close: () => getCurrentWindow().close(),
    startDragging: () => getCurrentWindow().startDragging(),
    isMaximized: () => getCurrentWindow().isMaximized(),
    isMinimized: () => getCurrentWindow().isMinimized(),
    onResized: (h) => getCurrentWindow().onResized(() => h()),
    isFocused: () => getCurrentWindow().isFocused(),
    onFocusChanged: (h) => getCurrentWindow().onFocusChanged(({ payload }) => h(payload)),
  }
}
