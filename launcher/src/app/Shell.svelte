<script lang="ts">
  import { getCurrentWebview } from '@tauri-apps/api/webview'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import { untrack } from 'svelte'
  import type { SettingsTabId } from '../lib/settings/layout'
  import { provideNavigate, provideStores } from '../lib/state/context'
  import { sayHdrLeftOff } from '../lib/state/hdrLeftOff'
  import { offerSaves } from '../lib/state/savesOffer'
  import { takeFirstSetupVisit } from '../lib/state/setupSeen'
  import type { Stores } from '../lib/state/stores'
  import { zoomFor } from '../lib/state/zoom'
  import { dueNews, latestNews, type News } from '../lib/news'
  import { onLinux } from '../lib/util'
  import { withViewTransition } from '../lib/ui/viewTransition'
  import Intro from './Intro.svelte'
  import GivenZipPrompt from './GivenZipPrompt.svelte'
  import MessagePrompt from './MessagePrompt.svelte'
  import NewsDialog from './NewsDialog.svelte'
  import NoticeHost from './NoticeHost.svelte'
  import PagePanel from './PagePanel.svelte'
  import PlayBar from './PlayBar.svelte'
  import type { Page } from './routes'
  import ReportDialog from './ReportDialog.svelte'
  import Scene from './Scene.svelte'
  import SelfInstallPrompt from './SelfInstallPrompt.svelte'
  import ShortcutsPrompt from './ShortcutsPrompt.svelte'
  import TopBar from './TopBar.svelte'

  let { stores }: { stores: Stores } = $props()

  // The stores of a mounted shell never change: the components below read them from the context.
  // svelte-ignore state_referenced_locally
  provideStores(stores)

  let page = $state<Page>('play')
  /** The SETTINGS tab a page asked for when it went there (none: its first tab). */
  let settingsTab = $state<SettingsTabId>()
  // The intro plays once per launch, unless motion is reduced; a press anywhere skips it.
  // svelte-ignore state_referenced_locally
  let introing = $state(stores.motion.intro)
  let uiin = $state(false)

  let size = $state({ width: window.innerWidth, height: window.innerHeight })
  let logicalSize = $state<{ width: number; height: number } | null>(null)
  // Not the backend's answer, which takes a second or two there: the first pages would be laid out for Windows.
  const isLinux = onLinux()
  const zoom = $derived(
    zoomFor(
      isLinux && logicalSize ? logicalSize.width : size.width,
      isLinux && logicalSize ? logicalSize.height : size.height,
      stores.uiScale.setting,
    ),
  )
  const playing = $derived(stores.run.state.kind === 'playing')

  function navigate(next: Page, tab?: SettingsTabId): void {
    if (next === page || introing) return
    settingsTab = tab
    if (stores.motion.animate && !isLinux) withViewTransition(() => (page = next)).catch(() => {})
    else page = next
  }

  // What the launcher has to say by itself comes one thing at a time, and never over a start, a game or an update: the
  // team's message, then once after an update the version's news (`newsSeen`), which wait for the message to be known.
  const latest = $derived(latestNews(stores.version))
  let reopened = $state.raw<News | null>(null)
  const quiet = $derived(!stores.run.active && stores.update.state.kind !== 'installing')
  const message = $derived(quiet ? stores.message.current : null)
  const due = $derived(
    quiet && stores.message.settled && stores.screen !== 'first-run'
      ? dueNews(stores.version, stores.settings.config.newsSeen ?? '')
      : null,
  )
  const news = $derived(reopened ?? due)

  function closeNews(): void {
    reopened = null
    stores.settings.markNewsSeen(stores.version)
  }

  // Pages go to another page through the same function as the tabs.
  provideNavigate(navigate)

  // The very first opening on this PC shows PC SETUP once, as the previous launcher did (`takeFirstSetupVisit`). With
  // the welcome on screen, its Continue does it (PlayPage): nothing opens behind it. Without the welcome (both paths
  // found by themselves) it opens at once, as soon as a page may change (after the intro).
  // svelte-ignore state_referenced_locally
  const welcome = stores.screen === 'first-run'
  $effect(() => {
    if (introing || welcome) return
    untrack(() => {
      if (takeFirstSetupVisit()) navigate('setup')
    })
  })

  // Saves found on this PC while Mandy has none: a notice offers the import once (`savesOffered`), never over the
  // install box, the shortcuts question or the welcome, nor during the intro.
  let savesOffer = false
  $effect(() => {
    if (savesOffer || introing || stores.selfInstall.shown || !stores.settings.config.shortcutsAsked) return
    if (stores.screen === 'first-run') return
    savesOffer = true
    untrack(() => {
      void offerSaves({
        commands: stores.commands,
        saves: stores.saves,
        settings: stores.settings,
        notices: stores.notices,
        open: () => navigate('setup'),
      })
    })
  })

  // HDR that the change of 2.2.0 left off is said once the intro is over.
  let hdrSaid = false
  $effect(() => {
    if (hdrSaid || introing) return
    hdrSaid = true
    untrack(() =>
      sayHdrLeftOff({
        settings: stores.settings,
        notices: stores.notices,
        open: () => navigate('settings', 'display'),
      }),
    )
  })

  // The start after an install removes the old copy (or says what to delete by hand).
  // svelte-ignore state_referenced_locally
  void stores.selfInstall.finish()

  function endIntro(): void {
    introing = false
    uiin = false
  }

  // The document's own attributes: the theme and whether continuous animations may run.
  $effect(() => {
    const root = document.documentElement
    root.dataset.theme = stores.settings.theme
    return () => delete root.dataset.theme
  })
  $effect(() => {
    const root = document.documentElement
    root.dataset.motion = stores.motion.animate ? 'on' : 'off'
    return () => delete root.dataset.motion
  })

  // A Mandy zip dropped anywhere on the window.
  $effect(() => {
    let gone = false
    let unlisten: (() => void) | undefined
    void stores.window
      .onFiles((drag) => stores.givenZip.drag(drag))
      .then((stop) => (gone ? stop() : (unlisten = stop)))
      .catch(() => {})
    return () => {
      gone = true
      unlisten?.()
    }
  })

  $effect(() => {
    const onResize = () => (size = { width: window.innerWidth, height: window.innerHeight })
    window.addEventListener('resize', onResize)
    return () => window.removeEventListener('resize', onResize)
  })

  // On Linux, native WebView zoom changes `window.innerWidth`, so read the real window size via Tauri instead.
  $effect(() => {
    if (!isLinux) return
    let active = true
    const refresh = () => {
      try {
        const win = getCurrentWindow()
        Promise.all([win.innerSize(), win.scaleFactor()])
          .then(([phys, scale]) => {
            if (!active) return
            const s = Math.max(0.5, scale)
            logicalSize = { width: phys.width / s, height: phys.height / s }
          })
          .catch(() => {})
      } catch {
        // Non-Tauri environments (tests/mock backend) have no native window handle.
      }
    }
    refresh()
    let off: (() => void) | undefined
    stores.window
      .onResized(() => refresh())
      .then((unlisten) => {
        if (!active) unlisten()
        else off = unlisten
      })
      .catch(() => {})
    return () => {
      active = false
      off?.()
    }
  })

  $effect(() => {
    if (!isLinux) return
    try {
      void getCurrentWebview()
        .setZoom(zoom)
        .catch(() => {})
    } catch {
      // Non-Tauri environments have no native webview.
    }
  })
</script>

<!--
  The frame is 1040 x 700 at zoom 1; under a zoom it is as many CSS pixels smaller, so it still fills the window, and never under 1040 x 700 (the zoom is capped by the window).
  The press that skips the intro is a convenience on the whole window, not a control: it has no role.
-->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="win"
  class:introing
  class:uiin
  data-testid="app-frame"
  data-page={page}
  style:zoom={isLinux ? undefined : zoom}
  style:width={isLinux ? '100%' : `${size.width / zoom}px`}
  style:height={isLinux ? '100%' : `${size.height / zoom}px`}
  onpointerdown={() => introing && endIntro()}
>
  <Scene {page} animate={stores.motion.animate} dim={playing} {introing} />
  <PagePanel {page} {settingsTab} {introing} {uiin} />
  {#if page !== 'play'}<PlayBar />{/if}
  <TopBar {page} onnavigate={navigate} onnews={latest ? () => (reopened = latest) : undefined} {introing} {uiin} />
  <NoticeHost />
  <!-- A launcher run from where the release was unpacked installs itself first, before anything else is asked. -->
  {#if !introing && stores.selfInstall.shown}
    <SelfInstallPrompt />
  {:else if !introing && !stores.settings.config.shortcutsAsked}
    <!-- The first start asks once whether to make the shortcuts, after the intro (`shortcutsAsked` in config.json). -->
    <ShortcutsPrompt />
  {:else if !introing && stores.report.open}
    <!-- The player asked for it: before what the launcher says by itself. -->
    <ReportDialog />
  {:else if !introing && message && !reopened}
    <MessagePrompt {message} />
  {:else if !introing && news}
    <NewsDialog {news} updated={!reopened} onclose={closeNews} />
  {/if}
  {#if !introing}<GivenZipPrompt />{/if}
  {#if introing}
    <Intro onuiin={() => (uiin = true)} onend={endIntro} />
  {/if}
</div>

<style>
  .win {
    position: absolute;
    left: 0;
    top: 0;
    overflow: hidden;
    /* Clips like hidden but is no scroll container (a focus() or a find cannot slide the interface sideways); the line
       above is for a browser without `clip`. */
    overflow: clip;
    background: var(--win-bg);
    color: var(--fg);
    isolation: isolate;
  }
</style>
