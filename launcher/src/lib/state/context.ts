import { getContext, setContext } from 'svelte'
import type { Page } from '../../app/routes'
import type { SettingsTabId } from '../settings/layout'
import type { Stores } from './stores'

const KEY = Symbol('launcher.stores')
const NAVIGATE = Symbol('launcher.navigate')

/**
 * Goes to a page: the shell owns the route, with its view transition and the intro's guard. `settingsTab` opens
 * SETTINGS on that tab (else on its first).
 */
export type Navigate = (page: Page, settingsTab?: SettingsTabId) => void

/** Makes the stores available to the components below the caller (call it while a component initialises). */
export function provideStores(stores: Stores): void {
  setContext(KEY, stores)
}

/** The stores of the app; throws when called outside it. */
export function useStores(): Stores {
  const stores = getContext<Stores | undefined>(KEY)
  if (!stores) throw new Error('useStores() was called outside the app: no stores were provided')
  return stores
}

/** Makes the shell's navigation available to the pages below it (call it while the shell initialises). */
export function provideNavigate(navigate: Navigate): void {
  setContext(NAVIGATE, navigate)
}

/** The way a page goes to another page; throws when called outside the shell. */
export function useNavigate(): Navigate {
  const navigate = getContext<Navigate | undefined>(NAVIGATE)
  if (!navigate) throw new Error('useNavigate() was called outside the shell: no navigation was provided')
  return navigate
}
