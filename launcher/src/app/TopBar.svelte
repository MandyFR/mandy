<script lang="ts">
  import logo from '../assets/logo/mandy-logo-full.svg'
  import { i18n, t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import { setupIssues } from '../lib/state/setupView'
  import { PAGES, PAGE_LABEL, panelId, tabId, type Page } from './routes'
  import StatusChip from './StatusChip.svelte'
  import UpdatePill from './UpdatePill.svelte'
  import WindowButtons from './WindowButtons.svelte'

  let {
    page,
    onnavigate,
    introing,
    uiin,
  }: {
    page: Page
    onnavigate: (page: Page) => void
    /** The intro is on: the bar waits (invisible) until `uiin`, then slides in. */
    introing: boolean
    uiin: boolean
  } = $props()

  const stores = useStores()

  /** Mandy's Discord server in the browser (a link the backend knows by name). */
  async function openDiscord(): Promise<void> {
    try {
      await stores.commands.openLink('discord')
    } catch (error) {
      stores.notices.push({ tone: 'error', title: t('setup.help.discord_failed'), body: String(error) })
    }
  }
  const { setup, run } = stores

  /** The PC SETUP badge counts what the page counts as to fix: the backend checks and the runtime packages (PLAY's status line names the same rows). */
  const toFix = $derived(setupIssues(stores).length)

  /** A run is under way: the Console tab's dot says output is coming. */
  const live = $derived(run.state.kind === 'starting' || run.state.kind === 'preparing' || run.state.kind === 'playing')

  let tabs = $state<Partial<Record<Page, HTMLButtonElement>>>({})
  let labels = $state<Partial<Record<Page, HTMLSpanElement>>>({})
  let underline = $state('')

  /** The underline sits under the label of the selected tab (not under its badge or dot). */
  function place(): void {
    const tab = tabs[page]
    const label = labels[page]
    if (!tab || !label) return
    underline = `translateX(${tab.offsetLeft + label.offsetLeft}px) scaleX(${label.offsetWidth / 10})`
  }

  $effect(() => {
    // The page, the language and the end of the intro move the labels.
    void [page, i18n.lang, introing]
    place()
  })

  $effect(() => {
    // The fonts arrive after the first layout and change the labels' widths.
    if (typeof document.fonts?.ready?.then === 'function') void document.fonts.ready.then(place)
  })

  function onkeydown(event: KeyboardEvent, from: Page): void {
    const at = PAGES.indexOf(from)
    let next: Page | undefined
    if (event.key === 'ArrowRight') next = PAGES[(at + 1) % PAGES.length]
    else if (event.key === 'ArrowLeft') next = PAGES[(at + PAGES.length - 1) % PAGES.length]
    else if (event.key === 'Home') next = PAGES[0]
    else if (event.key === 'End') next = PAGES[PAGES.length - 1]
    if (!next) return
    event.preventDefault()
    onnavigate(next)
    tabs[next]?.focus()
  }
</script>

<header
  class="top"
  class:onplay={page === 'play'}
  class:wait={introing && !uiin}
  class:enter={introing && uiin}
  data-tauri-drag-region
>
  <img class="mark" src={logo} alt="Mandy" />
  <!-- data-vt-moves: the tabs travel between PLAY and the other pages, so a press lost to that page change reaches a
       tab only once they stop, or when it was on that same tab before and after (withViewTransition). -->
  <div class="tabs" role="tablist" aria-label={t('top.pages')} data-vt-moves>
    {#each PAGES as id (id)}
      <button
        type="button"
        role="tab"
        id={tabId(id)}
        aria-controls={page === id ? panelId(id) : undefined}
        aria-selected={page === id}
        tabindex={page === id ? 0 : -1}
        bind:this={tabs[id]}
        onclick={() => onnavigate(id)}
        onkeydown={(event) => onkeydown(event, id)}
      >
        <span class="lbl" bind:this={labels[id]}>{t(PAGE_LABEL[id])}</span>
        {#if id === 'setup' && toFix > 0}
          <span class="n" data-testid="setup-badge">{toFix}</span>
        {/if}
        {#if id === 'console' && live}
          <span class="live loop" data-testid="live-dot"></span>
        {/if}
      </button>
    {/each}
    <span class="ul" style:transform={underline}></span>
  </div>
  <div class="right" data-tauri-drag-region>
    {#if setup.diagnostic}
      <span class="diag" data-tauri-drag-region>{t('top.diagnostic')}</span>
    {/if}
    <button type="button" class="discord" title={t('top.discord')} onclick={() => void openDiscord()}>Discord</button>
    <StatusChip />
    <UpdatePill />
    <WindowButtons />
  </div>
</header>

<style>
  .top {
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    height: var(--topbar-h);
    display: flex;
    align-items: center;
    padding-left: var(--topbar-pad-left);
    z-index: 6;
    view-transition-name: topbar;
  }
  /*
   * A popup of the bar is open (the update card, whose button carries data-bar-popup): the bar goes over the notice
   * column (8), which the card overlaps. Only then, and only for such a popup (another control's own list does not lift
   * the whole bar): at rest the quick settings drawer and its veil (7, 8) must cover the bar.
   */
  .top:has(:global([data-bar-popup][aria-expanded='true'])) {
    z-index: 9;
  }
  /* The intro: the bar is there but unseen until the reveal is well under way, then it slides in. */
  .top.wait {
    opacity: 0;
  }
  .top.enter {
    z-index: 22;
    animation: bar-in var(--dur-top-in) var(--ease-out) backwards;
  }
  @keyframes bar-in {
    from {
      opacity: 0;
      transform: translateY(-14px);
    }
  }

  .mark {
    position: absolute;
    left: 22px;
    top: 10px;
    width: 54px;
    height: 38px;
    object-fit: contain;
    object-position: 50% 50%;
    display: block;
    pointer-events: none;
    view-transition-name: logo;
    z-index: 1;
  }
  /* On PLAY the mark is the big logo, in the box of its glow (Logo.svelte): the same tokens. */
  .onplay .mark {
    left: var(--logo-play-x);
    top: var(--logo-play-y);
    width: var(--logo-play-w);
    height: var(--logo-play-h);
    filter: var(--logo-play-filter);
  }

  .tabs {
    position: relative;
    display: flex;
    height: 100%;
    align-items: center;
    gap: 2px;
    margin-left: 78px;
    view-transition-name: tabs;
  }
  .onplay .tabs {
    margin-left: 0;
  }
  .tabs button {
    position: relative;
    height: 100%;
    padding: 0 14px;
    font-size: var(--fs-tab);
    font-weight: var(--fw-label);
    font-stretch: var(--stretch-mid);
    letter-spacing: var(--tracking-tab);
    text-transform: uppercase;
    color: var(--sub);
    transition: color var(--dur-tab-colour) ease;
    display: inline-flex;
    align-items: center;
  }
  .tabs button:hover,
  .tabs button[aria-selected='true'] {
    color: var(--fg);
  }
  .n {
    display: inline-grid;
    place-items: center;
    min-width: 17px;
    height: 17px;
    margin-left: 7px;
    border-radius: var(--r-badge);
    background: var(--warn);
    color: var(--badge-ink);
    font-size: var(--fs-tiny);
    font-stretch: var(--stretch-normal);
    letter-spacing: 0;
    font-variant-numeric: tabular-nums;
  }
  .live {
    width: 6px;
    height: 6px;
    border-radius: var(--r-round);
    background: var(--ok);
    margin-left: 8px;
  }
  /* Zero specificity (:where): the motion rules of base.css on .loop (paused, reduced motion) always win. */
  :where(.live.loop) {
    animation: loop-blink var(--dur-blink-tab) ease-in-out infinite;
  }
  .ul {
    position: absolute;
    left: 0;
    bottom: 12px;
    height: 2px;
    width: 10px;
    background: var(--grad);
    transform-origin: 0 50%;
    transition: transform var(--dur-tab-underline) var(--ease-out);
  }

  .right {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 14px;
    height: 100%;
  }
  .discord {
    font-size: var(--fs-badge);
    font-weight: var(--fw-label);
    letter-spacing: var(--tracking-badge);
    color: var(--mute);
    padding: 4px 6px;
    border-radius: var(--r-diag);
    transition: color var(--dur-button) ease;
  }
  .discord:hover,
  .discord:focus-visible {
    color: var(--fg);
  }
  .diag {
    font-size: var(--fs-badge);
    font-weight: var(--fw-label);
    letter-spacing: var(--tracking-badge);
    text-transform: uppercase;
    padding: 4px 8px;
    border-radius: var(--r-diag);
    color: var(--warn);
    box-shadow: inset 0 0 0 1px var(--diag-line);
  }
</style>
