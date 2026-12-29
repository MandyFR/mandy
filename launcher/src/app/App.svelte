<script lang="ts">
  import { onMount } from 'svelte'
  import { loadBackend, type Backend } from '../lib/backend'
  import { i18n, pickLanguage, readStoredLanguage, t } from '../lib/i18n/index.svelte'
  import type { MotionEnv } from '../lib/state/motion.svelte'
  import { createStores, type Stores } from '../lib/state/stores'
  import { bootStores, connectStores, watchPaths } from '../lib/state/wiring.svelte'
  import { watchKeys } from '../lib/ui/keys'
  import Shell from './Shell.svelte'
  import { messageOf } from '../lib/util'

  let {
    backend: injected,
    motionEnv,
    onready,
  }: {
    /** Tests give their own backend; the app loads Tauri's (or the mock, in `pnpm dev:mock`). */
    backend?: Backend
    motionEnv?: MotionEnv
    /** Called once with the stores, when the app has started. */
    onready?: (stores: Stores) => void
  } = $props()

  let stores = $state.raw<Stores | null>(null)
  let failure = $state<string | null>(null)

  onMount(() => {
    let gone = false
    const disposers: (() => void)[] = []
    /** Something that must be undone when the app goes away, even if that already happened. */
    const own = (undo: () => void): void => {
      if (gone) undo()
      else disposers.push(undo)
    }
    own(watchKeys())

    void (async () => {
      try {
        // The last language used shows from the first frame; the saved configuration then has the final word.
        i18n.setLang(pickLanguage(readStoredLanguage(), navigator.languages))
        const backend = injected ?? (await loadBackend())
        const boot = await backend.commands.bootstrap()
        if (gone) return
        i18n.setLang(pickLanguage(boot.config.language, navigator.languages))

        const created = createStores(backend, boot, { motionEnv })
        own(() => created.dispose())
        own(await connectStores(created, backend))
        own(watchPaths(created))
        if (boot.notice) {
          created.notices.push({
            tone: 'error',
            title: t('notice.config_failed'),
            body: `${boot.notice}\n${boot.configPath}`,
          })
        }
        await bootStores(created)
        if (gone) return
        stores = created
        onready?.(created)
      } catch (error) {
        failure = messageOf(error)
      }
    })()

    return () => {
      gone = true
      for (const undo of disposers.splice(0)) undo()
    }
  })
</script>

{#if stores}
  <Shell {stores} />
{:else}
  <div class="boot" data-testid="app-frame">
    {#if failure}
      <div class="fail" role="alert">
        <b>{t('app.error.start')}</b>
        <p>{failure}</p>
      </div>
    {/if}
  </div>
{/if}

<style>
  .boot {
    position: absolute;
    inset: 0;
    background: var(--win-bg);
    display: grid;
    place-items: center;
  }
  .fail {
    max-width: var(--notice-w);
    padding: 14px 16px;
    border-radius: var(--r-notice);
    background: var(--surface-notice);
    box-shadow: var(--shadow-notice-error);
  }
  b {
    display: block;
    font-size: var(--fs-notice-title);
    font-weight: var(--fw-bold);
  }
  p {
    font-size: var(--fs-control);
    color: var(--mute);
  }
</style>
