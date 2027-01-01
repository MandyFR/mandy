// What connects the stores to the running app: the backend's events, the first reads, and the reload after a path change.

import { untrack } from 'svelte'
import type { Backend } from '../backend'
import type { PreparedFor, ProcessKind } from '../backend/types'
import { t, tBackend } from '../i18n/index.svelte'
import { advancedCacheDir } from '../settings/rules'
import { gameRecommendation } from './gameRecommendation'
import type { Stores } from './stores'

/** The same pipelines record: made for the same exe, card, driver, cache folder and Direct3D (or no record on either side). */
function samePrepared(a: PreparedFor | null, b: PreparedFor | null): boolean {
  if (a === null || b === null) return a === b
  const same = (part: keyof PreparedFor): boolean => a[part] === b[part]
  return (['exeSha256', 'gpu', 'driver', 'cacheDir', 'direct3d'] as const).every(same)
}

/**
 * Subscribes the stores to the backend's events: the run (process-status, process-log), the console (process-log), the
 * stats (launcher-stats; a changed pipelines record reads the pipelines state again), and the end of a profile run as a
 * notice (process-status). Returns the function that removes every listener.
 */
export async function connectStores(stores: Stores, backend: Backend): Promise<() => void> {
  const offs: (() => void)[] = []
  const undo = () => {
    for (const off of offs.splice(0)) off()
  }
  try {
    offs.push(await stores.run.connect())

    // The kind of the process the log lines belong to (a profile run's too).
    let label: ProcessKind | null = null
    offs.push(
      await backend.events.onProcessStatus((status) => {
        const profileWasActive = stores.profileActive.current
        stores.profileActive.set(status.kind === 'profile' && status.active)
        label = status.kind
        // The profile run has no screen of its own: how it ended is a notice (legacy setNotice at a run's end).
        if (status.kind === 'profile' && profileWasActive && !status.active && status.message) {
          stores.notices.push({ tone: status.failed ? 'error' : 'info', title: tBackend(status.message) })
        }
      }),
    )
    offs.push(
      await backend.events.onProcessLog((lines) => {
        stores.console.append(lines, label)
      }),
    )
    offs.push(
      await backend.events.onLauncherStats((s) => {
        const before = stores.stats.current?.preparedFor ?? null
        stores.stats.set(s)
        // The backend writes the record at "The pipeline list is made", in the middle of a run: PLAY and PC SETUP's
        // shaders row follow it from then on, not only from the run's end (whose read would show "(Not) ready" first).
        if (!samePrepared(before, s.preparedFor ?? null)) void stores.prepare.refresh()
      }),
    )
    offs.push(await backend.events.onPlaytimeChanged(() => void stores.playtime.refresh()))
    offs.push(await stores.textures.connect())
    offs.push(showRunErrors(stores))
  } catch (error) {
    undo()
    throw error
  }
  return undo
}

/**
 * A refused start or stop (`run.error`) is shown as one error notice for as long as the error stands. It lives here, not
 * in a page: the page panel unmounts the PLAY page on every tab change. Dismissing the notice clears the error, so it is
 * not shown again; an error that clears by itself (the next stop or play, or a status that changes the run's kind)
 * takes its notice with it.
 * Returns the function that stops it.
 */
function showRunErrors(stores: Stores): () => void {
  return $effect.root(() => {
    let shown: { message: string; id: string } | null = null
    $effect(() => {
      const message = stores.run.error
      untrack(() => {
        if (shown?.message === message) return
        if (shown) {
          const { id } = shown
          shown = null
          stores.notices.dismiss(id)
        }
        if (message === null) return
        const id = stores.notices.push({
          tone: 'error',
          title: t('play.notice.run_error'),
          // The backend's own words, in the language when its table has them (as the crash notice's body).
          body: tBackend(message),
          // Only the error this notice shows: a newer one (this notice is being replaced) is not the player's to dismiss.
          ondismiss: () => {
            if (stores.run.error === message) stores.run.clearError()
          },
        })
        shown = { message, id }
      })
    })
  })
}

/** Looks for the game on the drives, and says so when its whole folder takes the place of another. */
export async function findGame(stores: Stores): Promise<void> {
  const replaced = await stores.settings.findGame(() => stores.run.active || stores.profileActive.current)
  if (!replaced) return
  const folder = stores.settings.config.paths.gameDir
  stores.notices.push({ tone: 'info', title: t('game.found.title'), body: t('game.found.body', { folder }) })
}

/**
 * The first reads. The first frame waits only for what the first PLAY screen shows: the pipelines status, the game's
 * settings values and the check of the saved game folder and leonida.exe (one refused since the last start brings the
 * first run back, legacy `refreshReady`). Everything else is started and arrives on its own, each store showing its own
 * loading state:
 * the PC checks (after the settings values, which they send: texture detail decides the VRAM check on a small card),
 * the runtime packages (the top bar badge counts a missing one), the stats, frame generation tools, the game's recommendation (when shown: gameRecommendation.ts), the hardware (then the MFG default for the card) and the
 * search for the game on the drives, the launcher update check and the team's message (network). Once both the packages and the card are known, the missing packages install
 * themselves (legacy `autoInstallRuntimes`). A rejection of any of them is handled here.
 */
export async function bootStores(stores: Stores): Promise<void> {
  const quiet = (work: Promise<unknown>): void => void work.catch(() => {})
  const values = stores.settings.loadValues()
  quiet(values.then(() => stores.setup.refresh()))
  quiet(stores.stats.refresh())
  quiet(stores.fgTools.refresh())
  quiet(stores.ditto.refresh())
  const engine = stores.engine.refresh()
  quiet(engine)
  quiet(stores.textures.refresh())
  quiet(stores.cardTextures.refresh())
  // Read only for the card on PLAY, which is not shown (gameRecommendation.ts).
  if (gameRecommendation.shown) quiet(stores.recommend.refresh())
  const hardware = stores.hardware.refresh().then(() => stores.settings.applyMfgDefault(stores.hardware.current))
  quiet(hardware)
  quiet(Promise.all([hardware, engine]).then(() => stores.engine.settle(stores.hardware.current)))
  // While the first start's install box is up (`selfInstall.shown`), nothing is written beside this exe (the runtime
  // packages) and no update is looked for: the launcher is about to move to its own folder, which installs them.
  const installing = stores.selfInstall.shown
  if (!installing) {
    quiet(findGame(stores))
    quiet(stores.update.check())
    stores.update.follow()
    quiet(stores.message.start())
    quiet(stores.report.follow(true))
  }
  const runtimes = stores.runtimes.refresh()
  if (!installing) {
    quiet(Promise.allSettled([runtimes, hardware]).then(() => stores.runtimes.autoInstall(stores.hardware.current)))
  }
  await Promise.allSettled([stores.prepare.refresh(), values, stores.settings.checkSavedPaths()])
}

/**
 * Reads what depends on the paths again after one of them changes (game folder, leonida.exe, data folder, cache
 * folder): the game's settings, the runtimes (a new leonida.exe's missing ones then install themselves), the pipelines
 * status and the PC checks; the last two also when the cache folder typed in Advanced changes. Returns the function
 * that stops watching.
 */
export function watchPaths(stores: Stores): () => void {
  return $effect.root(() => {
    let first = true
    $effect(() => {
      const p = stores.settings.config.paths
      const key = JSON.stringify([p.gameDir, p.leonidaExe, p.dataDir, p.cacheDir])
      untrack(() => {
        if (first) {
          first = false
          return
        }
        void key
        // The PC checks send the game's texture detail: they wait for the settings read.
        void stores.settings.loadValues().then(() => stores.setup.refresh())
        void stores.runtimes.refresh().then(() => {
          if (!stores.selfInstall.shown) return stores.runtimes.autoInstall(stores.hardware.current)
        })
        void stores.prepare.refresh()
        void stores.engine.refresh().then(() => stores.engine.settle(stores.hardware.current))
        void stores.textures.refresh()
        void stores.cardTextures.refresh()
        void stores.ditto.refresh()
        void stores.saves.readCurrent()
      })
    })
    // Each engine prepares its own.
    let engine = untrack(() => stores.engine.native)
    $effect(() => {
      const next = stores.engine.native
      if (next === engine) return
      engine = next
      untrack(() => void stores.prepare.refresh())
    })
    // Mandy's Direct3D 12 went, or was installed again: the pipelines there are may be another one's (stats.rs `direct3d`).
    const direct3d = (): string | undefined => stores.runtimes.packages.find(({ id }) => id === 'agility')?.status
    let had = untrack(direct3d)
    $effect(() => {
      const has = direct3d()
      if (has === had) return
      if (had !== undefined) untrack(() => void stores.prepare.refresh())
      had = has
    })
    // A LEONIDA_CACHE_DIR typed in Advanced is the cache folder a run uses (process.rs `run_cache_dir`): the pipelines'
    // state and the PC checks (its drive's free space) are read again when the folder it names changes, not at each
    // edit of the options (a read of the state hashes leonida.exe).
    let folder = advancedCacheDir(untrack(() => stores.settings.config.launch.advanced))
    $effect(() => {
      const next = advancedCacheDir(stores.settings.config.launch.advanced)
      if (next === folder) return
      folder = next
      untrack(() => {
        void stores.prepare.refresh()
        void stores.setup.refresh()
      })
    })
  })
}
