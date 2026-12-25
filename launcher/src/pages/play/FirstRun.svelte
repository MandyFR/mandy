<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import type { Paths } from '../../lib/backend/types'
  import { t, tBackend, type MessageId } from '../../lib/i18n/index.svelte'
  import { useNavigate, useStores } from '../../lib/state/context'
  import { setupProblems, WRITTEN_FOLDERS } from '../../lib/state/setupRules'
  import { createShortcuts } from '../../lib/state/shortcuts'
  import Button from '../../lib/ui/Button.svelte'
  import Lnk from './Lnk.svelte'
  import SavesStep from './SavesStep.svelte'
  import { messageOf } from '../../lib/util'

  let { oncontinue, el = $bindable() }: { oncontinue: () => void; el?: HTMLElement } = $props()

  const { settings, dialogs, notices, commands, saves, firstSteps } = useStores()
  const navigate = useNavigate()

  // Written out so that `pnpm i18n` sees every id.
  const FOLDER_LABEL: Partial<Record<keyof Paths, MessageId>> = {
    dataDir: 'settings.paths.dataDir.label',
    cacheDir: 'settings.paths.cacheDir.label',
  }

  const paths = $derived(settings.config.paths)
  /**
   * The saved paths the backend refused at start: those lock PLAY and mark a step bad. An edit refused in SETTINGS keeps
   * the saved path (still good) and shows on its row only.
   */
  const locked = $derived(settings.savedPathErrors)
  /** The backend is checking a folder just chosen. */
  let checking = $state(false)
  /** Why the folder chosen here was refused (the saved one is unchanged); cleared by the next choice or saved folder. */
  let pickError = $state<string | null>(null)
  $effect(() => {
    void paths.gameDir
    untrack(() => (pickError = null))
  })

  const folderOk = $derived(paths.gameDir.trim() !== '' && !locked.gameDir)
  const filesOk = $derived(paths.leonidaExe.trim() !== '' && !locked.leonidaExe)
  const folderError = $derived(pickError ?? locked.gameDir ?? null)
  const ready = $derived(folderOk && filesOk && setupProblems(paths, locked).length === 0)
  /** The saved data or cache folder the backend refuses: they are set in SETTINGS › Game & Paths (legacy "Fix in Game & Paths"). */
  const refused = $derived(
    WRITTEN_FOLDERS.filter((key) => locked[key]).map((key) => {
      const label = FOLDER_LABEL[key]
      return {
        key,
        text: t('firstrun.paths.refused', { folder: label ? t(label) : key, reason: tBackend(locked[key] ?? '') }),
      }
    }),
  )

  onMount(() => firstSteps.hold())

  /** The saves Continue imports first; null: none. */
  let save = $state<string | null>(null)
  /** The first start's question about the shortcuts is one of the steps: their only one with nothing to show. */
  const asksShortcuts = $derived(!settings.config.shortcutsAsked)
  let shortcuts = $state(true)

  /** Imports the saves chosen, then goes on; a refusal is said in their step, and nothing else happens. */
  async function go(): Promise<void> {
    if (save !== null) {
      await saves.import(save)
      if (saves.results[save]?.failed) return
      // PLAY's line says it, right under the button.
      void saves.readCurrent()
    }
    if (asksShortcuts) {
      settings.markShortcutsAsked()
      if (shortcuts) void createShortcuts(commands, (notice) => void notices.push(notice))
    }
    oncontinue()
  }

  async function choose(): Promise<void> {
    try {
      const picked = await dialogs.pickFolder(paths.gameDir || undefined, t('firstrun.folder.title'))
      if (!picked) return
      checking = true
      pickError = null
      pickError = await settings.setPath('gameDir', picked)
    } catch (error) {
      notices.push({
        tone: 'error',
        title: t('firstrun.folder.title'),
        body: messageOf(error),
      })
    } finally {
      checking = false
    }
  }
</script>

<section class="firstrun" data-testid="first-run" bind:this={el} aria-label={t('play.headline.welcome')}>
  <div class="step" class:on={!folderOk} class:ok={folderOk}>
    <span class="num">{folderOk ? '✓' : 1}</span>
    <div>
      <div class="tt">{t('firstrun.folder.title')}</div>
      <div class="dd" class:bad={!!folderError}>
        {(folderError && tBackend(folderError)) ||
          (folderOk ? paths.gameDir : t(settings.findingGame ? 'firstrun.folder.searching' : 'firstrun.folder.empty'))}
      </div>
    </div>
    <Button variant={folderOk ? 'ghost' : 'primary'} small onclick={choose}>
      {folderOk ? t('firstrun.folder.change') : t('firstrun.folder.choose')}
    </Button>
  </div>
  <div class="step" class:on={folderOk && !filesOk} class:ok={filesOk}>
    <span class="num">{filesOk ? '✓' : 2}</span>
    <div>
      <div class="tt">{t('firstrun.files.title')}</div>
      <div class="dd" class:bad={folderOk && !checking && !filesOk}>
        {#if !folderOk}
          {t('firstrun.files.pending')}
        {:else if checking}
          {t('firstrun.files.checking')}
        {:else if filesOk}
          {t('firstrun.files.found')}
        {:else}
          {locked.leonidaExe ? tBackend(locked.leonidaExe) : t('firstrun.files.missing')}
        {/if}
      </div>
    </div>
    <span></span>
  </div>
  {#if refused.length > 0}
    <div class="paths">
      {#each refused as line (line.key)}
        <div class="dd bad">{line.text}</div>
      {/each}
      <Lnk onclick={() => navigate('settings', 'paths')}>
        {t('firstrun.paths.fix', { page: t('nav.settings'), tab: t('settings.tab.paths') })}
      </Lnk>
    </div>
  {/if}
  <SavesStep bind:chosen={save} active={ready} />
  {#if asksShortcuts}
    <label class="shortcuts">
      <input type="checkbox" bind:checked={shortcuts} />
      <span>{t('firstrun.shortcuts')}</span>
    </label>
  {/if}
  <div class="go">
    <Button variant={ready ? 'primary' : 'ghost'} disabled={!ready || saves.busy !== null} onclick={() => void go()}>
      {t(save === null ? 'firstrun.continue' : 'firstrun.import')}
    </Button>
  </div>
</section>

<style>
  .firstrun {
    position: absolute;
    right: var(--page-margin);
    bottom: var(--cta-bottom);
    width: var(--first-run-w);
    padding: var(--first-run-pad);
    display: flex;
    flex-direction: column;
    gap: 4px;
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-panel);
  }
  .firstrun :global(.step) {
    display: grid;
    grid-template-columns: 30px 1fr auto;
    align-items: center;
    gap: 2px 12px;
    padding: 12px 0;
    border-top: 1px solid var(--line);
  }
  .firstrun > :global(.step:first-of-type) {
    border-top: 0;
  }
  .firstrun :global(.num) {
    width: 24px;
    height: 24px;
    border-radius: var(--r-round);
    display: grid;
    place-items: center;
    font-size: var(--fs-hint);
    font-weight: var(--fw-card);
    box-shadow: inset 0 0 0 1px var(--step-ring);
    color: var(--mute);
  }
  .firstrun :global(.step.on .num) {
    background: var(--cream);
    color: var(--ink);
    box-shadow: none;
  }
  .firstrun :global(.step.ok .num) {
    background: var(--ok-bg);
    color: var(--ok);
    box-shadow: none;
  }
  .firstrun :global(.tt) {
    font-size: var(--fs-notice-title);
    font-weight: var(--fw-label);
  }
  .firstrun :global(.dd) {
    font-size: var(--fs-hint);
    color: var(--mute);
    overflow-wrap: anywhere;
  }
  .firstrun :global(.dd.bad) {
    color: var(--bad);
  }
  .paths {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
    padding: 12px 0 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-hint);
  }
  .shortcuts {
    display: flex;
    align-items: center;
    gap: 10px;
    padding-top: 12px;
    margin-top: 8px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-hint);
    color: var(--mute);
    cursor: pointer;
  }
  .shortcuts input {
    margin: 0;
    accent-color: var(--accent);
  }
  /* Continue spans the panel, as the mockup's button does (it is a direct child of its flex column there). */
  .go {
    margin-top: 10px;
    display: flex;
    flex-direction: column;
  }
</style>
