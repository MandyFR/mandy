<script lang="ts">
  import type { UpdateInfo, UpdateProgress } from '../lib/backend/types'
  import { formatCount, formatDay } from '../lib/i18n/format'
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import Button from '../lib/ui/Button.svelte'
  import { onLinux } from '../lib/util'
  import { versionName } from '../lib/version'

  let {
    version: label = true,
  }: {
    /** Without an update, show the version: a press checks for one, and shows the older versions. */
    version?: boolean
  } = $props()

  const { update, notices, version, givenZip } = useStores()

  /** "Up to date" shows on the version label this long after a manual check that found nothing. */
  const UP_TO_DATE_MS = 3000
  const MB = 1024 * 1024

  /**
   * The update on offer. Kept while the state moves on to a new check, an install or a failure (the pill must not vanish
   * under the player's finger); dropped once a check finds nothing newer.
   */
  let known = $state<UpdateInfo | null>(null)
  $effect.pre(() => {
    const state = update.state
    if (state.kind === 'available') known = state.info
    else if (state.kind === 'up-to-date') known = null
  })

  let open = $state(false)
  let upToDate = $state(false)
  let flashTimer: ReturnType<typeof setTimeout> | undefined
  let card = $state<HTMLElement>()
  let pill = $state<HTMLButtonElement>()

  /** The version's own card: the older versions to go back to. */
  const about = $derived(givenZip.older !== undefined)
  const checking = $derived(update.state.kind === 'checking')
  const installing = $derived(update.state.kind === 'installing')
  const mb = (bytes: number) => formatCount(Math.max(1, Math.round(bytes / MB)))

  /** What the card says while it installs, and how far along the bar is (null: unknown). */
  function installView(progress: UpdateProgress | null): { text: string; fraction: number | null } {
    switch (progress?.stage) {
      case 'downloading':
        if (progress.total !== null && progress.total > 0) {
          return {
            text: t('update.downloading', { done: mb(progress.bytes), size: mb(progress.total) }),
            fraction: Math.min(1, progress.bytes / progress.total),
          }
        }
        return { text: t('update.downloading_plain'), fraction: null }
      case 'verifying':
        return { text: t('update.verifying'), fraction: 1 }
      case 'installing':
        return { text: t('update.installing'), fraction: 1 }
      case 'restarting':
        return { text: t('update.restarting'), fraction: 1 }
      default:
        return { text: t('update.preparing'), fraction: null }
    }
  }

  const view = $derived.by(() => {
    const state = update.state
    return state.kind === 'installing' ? installView(state.progress) : null
  })

  async function checkNow(): Promise<void> {
    await update.check()
    const state = update.state
    if (state.kind === 'up-to-date') {
      upToDate = true
      clearTimeout(flashTimer)
      flashTimer = setTimeout(() => (upToDate = false), UP_TO_DATE_MS)
    } else if (state.kind === 'failed') {
      if (state.silent) notices.push({ tone: 'info', title: t('settings.section.updates'), body: state.message })
      else notices.push({ tone: 'error', title: t('update.check_failed'), body: state.message })
    }
  }

  function close(): void {
    open = false
    givenZip.closeOlder()
  }

  function press(): void {
    if (about) return givenZip.closeOlder()
    void givenZip.offerOlder()
    void checkNow()
  }

  async function install(): Promise<void> {
    await update.install()
    const state = update.state
    if (state.kind === 'failed') notices.push({ tone: 'error', title: t('update.failed'), body: state.message })
  }

  $effect(() => () => clearTimeout(flashTimer))

  // Nothing to show once there is no update: the card closes with it.
  $effect(() => {
    if (known === null) open = false
    else givenZip.closeOlder()
  })

  // A press outside the card and the pill closes it (not while it installs); Escape too, unless a control inside already
  // used it (a nested handler that took Escape wins, as in the drawer).
  $effect(() => {
    if (!open && !about) return
    const onPress = (event: PointerEvent) => {
      if (installing) return
      const target = event.target as Node | null
      if (target && (card?.contains(target) || pill?.contains(target))) return
      close()
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented && !installing) close()
    }
    document.addEventListener('pointerdown', onPress, true)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('pointerdown', onPress, true)
      document.removeEventListener('keydown', onKey)
    }
  })
</script>

{#if known}
  <button
    type="button"
    class="upd"
    data-testid="update-pill"
    data-bar-popup
    bind:this={pill}
    aria-haspopup="dialog"
    aria-expanded={open}
    onclick={() => (open = !open)}
  >
    <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M6 1.5v7M3 5.5l3 3 3-3M2 10.5h8" /></svg>
    <span>{t('top.update_pill', { version: versionName(known.latestVersion) })}</span>
  </button>
  {#if open}
    <div
      class="card"
      role="dialog"
      aria-label={t('update.title', { version: versionName(known.latestVersion) })}
      bind:this={card}
    >
      <b>{t('update.title', { version: versionName(known.latestVersion) })}</b>
      {#if view}
        <p>{view.text}</p>
        <div class="bar"><i style:transform="scaleX({view.fraction ?? 0})"></i></div>
      {:else}
        {#if known.assetSize !== null}<p>{t('update.size', { size: mb(known.assetSize) })}</p>{/if}
        <div class="acts">
          <Button variant="ghost" small onclick={() => (open = false)}>{t('update.later')}</Button>
          <Button variant="primary" small disabled={checking || installing} onclick={() => void install()}>
            {t(onLinux() ? 'update.go_on' : 'update.go')}
          </Button>
        </div>
      {/if}
    </div>
  {/if}
{:else if label}
  <button
    type="button"
    class="ver"
    data-bar-popup
    bind:this={pill}
    aria-haspopup="dialog"
    aria-expanded={about}
    title={t('update.older')}
    disabled={checking}
    onclick={press}
  >
    {checking
      ? t('top.checking')
      : upToDate
        ? t('top.up_to_date')
        : t('top.version', { version: versionName(version) })}
    <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 4.5 6 8l3.5-3.5" /></svg>
  </button>
  {#if givenZip.older !== undefined}
    <div class="line" role="dialog" aria-label={t('update.older')} data-testid="older-versions" bind:this={card}>
      <h3>{t('update.older')}</h3>
      <p role="status">
        {givenZip.older === null
          ? t('update.older_looking')
          : t(givenZip.older.length > 0 ? 'update.older_body' : 'update.older_none')}
      </p>
      <ol>
        <li class="now" aria-current="true">
          <i></i><b>{versionName(version)}</b><small>{t('update.older_current')}</small>
        </li>
        {#each givenZip.older ?? [] as { version: older, date } (older)}
          <li>
            <button type="button" onclick={() => void givenZip.goBack(older)}>
              <i></i><b>{versionName(older)}</b><small>{formatDay(date)}</small>
            </button>
          </li>
        {/each}
      </ol>
    </div>
  {/if}
{/if}

<style>
  /* A button (it checks for updates) drawn as the mockup's plain version text: no padding. */
  .ver {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 9px;
    border-radius: var(--r-update-pill);
    font-size: var(--fs-hint);
    color: var(--mute);
    background: rgb(255 255 255 / 0.07);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .ver svg {
    width: 11px;
    height: 11px;
    stroke: currentColor;
    fill: none;
    stroke-width: 1.8;
    transition: transform var(--dur-update-fade) var(--ease-out);
  }
  .ver[aria-expanded='true'] svg {
    transform: rotate(180deg);
  }
  .ver:hover:not(:disabled),
  .ver[aria-expanded='true'] {
    color: var(--fg);
    background: rgb(255 255 255 / 0.13);
  }
  .ver:disabled {
    cursor: default;
  }
  .upd {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: 26px;
    padding: 0 10px;
    border-radius: var(--r-update-pill);
    font-size: var(--fs-hint);
    font-weight: var(--fw-bold);
    background: var(--cream);
    color: var(--ink);
  }
  .upd svg {
    width: 12px;
    height: 12px;
    stroke: currentColor;
    fill: none;
    stroke-width: 2;
  }
  .card {
    position: absolute;
    top: var(--update-card-top);
    right: var(--update-card-right);
    width: var(--update-card-w);
    z-index: 9;
    padding: var(--update-card-pad);
    border-radius: var(--r-update);
    background: var(--surface-update);
    box-shadow: var(--shadow-update);
    transform-origin: 85% 0;
    animation: card-in var(--dur-update-move) var(--ease-out) both;
  }
  .card b {
    display: block;
    font-size: var(--fs-card-title);
    font-weight: var(--fw-card);
    margin-bottom: 3px;
  }
  .card p {
    white-space: normal;
    font-size: var(--fs-control);
    color: var(--mute);
    font-variant-numeric: tabular-nums;
  }
  /* The versions as a line in time: this one on top, the older ones below it. */
  .line {
    position: absolute;
    top: var(--update-card-top);
    right: var(--update-card-right);
    width: 268px;
    z-index: 9;
    padding: 16px 12px 12px;
    border-radius: var(--r-update);
    background: var(--surface-update);
    box-shadow: var(--shadow-update);
    transform-origin: 85% 0;
    animation: card-in var(--dur-update-move) var(--ease-out) both;
  }
  .line h3 {
    padding: 0 8px;
    font-size: var(--fs-control);
    font-weight: var(--fw-bold);
    color: var(--fg);
  }
  .line ol {
    position: relative;
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .line li {
    position: relative;
  }
  .line li:not(:last-child)::after {
    content: '';
    position: absolute;
    left: 14px;
    top: 28px;
    height: 20px;
    width: 2px;
    background: rgb(255 255 255 / 0.2);
    pointer-events: none;
  }
  .line .now:not(:last-child)::after {
    background: linear-gradient(#c026d3, rgb(255 255 255 / 0.2));
  }
  .line .now,
  .line button {
    display: flex;
    align-items: center;
    width: 100%;
    height: 38px;
    padding: 0 8px;
    border-radius: var(--r-update-pill);
    font-size: var(--fs-row);
    color: var(--fg);
    text-align: left;
  }
  .line button:hover,
  .line button:focus-visible {
    background: rgb(255 255 255 / 0.08);
  }
  .line i {
    flex: none;
    width: 10px;
    height: 10px;
    margin: 0 14px 0 2px;
    border-radius: 50%;
    box-shadow: 0 0 0 2px rgb(255 255 255 / 0.4);
    transition: box-shadow var(--dur-update-fade) var(--ease-out);
  }
  .line .now i {
    background: var(--grad);
    box-shadow: 0 0 0 4px rgb(192 38 211 / 0.28);
  }
  .line button:hover i,
  .line button:focus-visible i {
    box-shadow: 0 0 0 2px var(--fg);
  }
  .line b {
    font-weight: var(--fw-bold);
    font-variant-numeric: tabular-nums;
  }
  .line small {
    margin-left: auto;
    font-size: var(--fs-hint);
    color: var(--sub);
  }
  .line p {
    padding: 4px 8px 10px;
    line-height: 1.4;
    font-size: var(--fs-hint);
    color: var(--sub);
    white-space: normal;
  }
  .acts {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
    margin-top: 14px;
  }
  .bar {
    height: 4px;
    border-radius: var(--r-bar);
    background: var(--update-track);
    overflow: hidden;
    margin-top: 12px;
  }
  .bar i {
    display: block;
    height: 100%;
    width: 100%;
    background: var(--grad);
    transform-origin: 0 50%;
    transition: transform var(--dur-update-fade) linear;
  }
  @keyframes card-in {
    from {
      opacity: 0;
      transform: translateY(-6px) scale(0.98);
    }
  }
</style>
