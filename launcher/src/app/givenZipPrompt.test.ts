import { render, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, test, vi } from 'vitest'
import type { Commands } from '../lib/backend/commands'
import type { GivenZip } from '../lib/backend/types'
import { i18n } from '../lib/i18n/index.svelte'
import { testBackend } from '../lib/state/fixtures/testBackend'
import type { MotionEnv } from '../lib/state/motion.svelte'
import type { Stores } from '../lib/state/stores'
import App from './App.svelte'

afterEach(() => i18n.setLang('en'))

const env: MotionEnv = {
  now: () => Date.now(),
  setTimer: () => () => {},
  listen: () => () => {},
  visible: () => true,
  focused: () => Promise.resolve(true),
  onFocusChanged: () => Promise.resolve(() => {}),
  reducedMotion: () => ({ matches: true, onChange: () => () => {} }),
  minimized: () => Promise.resolve(false),
  onResized: () => Promise.resolve(() => {}),
}

const PATH = 'D:\\mandy-win64.zip'

/** The app with a zip dropped on its window, which the backend says is `zip`. */
async function drop(zip: Partial<GivenZip>, installZip: Commands['installZip'] = async () => null) {
  const given = { path: PATH, version: '2.2.1', currentVersion: '2.2.0', origin: 'official' as const, older: false }
  const t = testBackend({ commands: { lookAtZip: async () => ({ ...given, ...zip }), installZip } })
  let stores!: Stores
  render(App, { backend: t.backend, motionEnv: env, onready: (s: Stores) => (stores = s) })
  await screen.findByRole('tablist')
  await waitFor(() => expect(t.listeners().files).toBe(1))
  return { t, stores }
}

describe('a zip dropped on the window', () => {
  test('the official file: one press installs it', async () => {
    const { t, stores } = await drop({})
    t.emit.files({ kind: 'over' })
    expect(await screen.findByTestId('zip-drop')).toHaveTextContent('Drop the zip to install Mandy')
    t.emit.files({ kind: 'drop', paths: [PATH] })
    const box = await screen.findByRole('dialog', { name: 'Mandy 2.2.1' })
    expect(box).toHaveTextContent('This file is the official Mandy 2.2.1.')
    const install = within(box).getByRole('button', { name: 'Install and restart' })
    expect(install).toHaveFocus()
    await userEvent.setup().click(install)
    await waitFor(() => expect(stores.givenZip.state.kind).toBe('installing'))
  })

  test('on Linux the launcher does not restart: the button does not say so, and the box goes once the files are in', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15')
    const { t, stores } = await drop({}, async () => '/games/mandy/leonida.exe')
    t.emit.files({ kind: 'drop', paths: [PATH] })
    await userEvent.setup().click(await screen.findByRole('button', { name: 'Install' }))
    expect(await screen.findByText('Mandy 2.2.1 is installed')).toBeInTheDocument()
    expect(screen.queryByTestId('given-zip')).not.toBeInTheDocument()
    expect(stores.settings.config.paths.leonidaExe).toBe('/games/mandy/leonida.exe')
    vi.restoreAllMocks()
  })

  test('a file nobody could check, and an older one: said, and Cancel is what Enter presses', async () => {
    const { t, stores } = await drop({ version: '2.1.4', origin: 'unknown', older: true })
    i18n.setLang('fr')
    t.emit.files({ kind: 'drop', paths: [PATH] })
    const box = await screen.findByRole('dialog', { name: 'Mandy 2.1.4' })
    expect(box).toHaveTextContent('Je n’ai pas pu vérifier d’où vient ce fichier.')
    expect(box).toHaveTextContent('Cette version est plus ancienne que la tienne (2.2.0).')
    expect(within(box).getByRole('button', { name: 'Annuler' })).toHaveFocus()
    expect(within(box).getByRole('button', { name: 'Installer quand même' })).toBeInTheDocument()
    await userEvent.setup().keyboard('{Enter}')
    expect(stores.givenZip.state.kind).toBe('idle')
  })

  test('a file that is not the official one: there is nothing to install', async () => {
    const { t } = await drop({ origin: 'another' })
    t.emit.files({ kind: 'drop', paths: [PATH] })
    const box = await screen.findByRole('dialog', { name: 'Mandy 2.2.1' })
    expect(box).toHaveTextContent('This file is not the official Mandy 2.2.1')
    expect(within(box).getAllByRole('button')).toHaveLength(1)
  })
})
