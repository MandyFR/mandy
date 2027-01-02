<script lang="ts">
  import logo from '../assets/logo/mandy-logo-full.svg'
  import { i18n, t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import { setupIssues } from '../lib/state/setupView'
  import { onMac } from '../lib/util'
  import { PAGE_LABEL, pagesHere, panelId, tabId, type Page } from './routes'
  import StatusChip from './StatusChip.svelte'
  import UpdatePill from './UpdatePill.svelte'
  import WindowButtons from './WindowButtons.svelte'

  let {
    page,
    onnavigate,
    onnews,
    introing,
    uiin,
  }: {
    page: Page
    onnavigate: (page: Page) => void
    /** Opens the last version's news; none when there is nothing to show. */
    onnews?: () => void
    /** The intro is on: the bar waits (invisible) until `uiin`, then slides in. */
    introing: boolean
    uiin: boolean
  } = $props()

  const stores = useStores()
  const pages = pagesHere()
  /** macOS puts its own three buttons over the bar's left end (main.rs, `title_bar_style`). */
  const mac = onMac()

  /** Mandy's Discord server in the browser (a link the backend knows by name). */
  async function openDiscord(): Promise<void> {
    try {
      await stores.commands.openLink('discord')
    } catch (error) {
      stores.notices.push({ tone: 'error', title: t('setup.help.discord_failed'), body: String(error) })
    }
  }

  /** Where who wants to can give something for the work on Mandy (a link the backend knows by name). */
  async function openCoffee(): Promise<void> {
    try {
      await stores.commands.openLink('coffee')
    } catch (error) {
      stores.notices.push({ tone: 'error', title: t('top.coffee_failed'), body: String(error) })
    }
  }
  const { setup, run } = stores

  /** The languages whose words fill the bar of a 1040 px frame: its spaces are smaller there. */
  const LONG = ['fr', 'de', 'es', 'pt']

  /** The PC SETUP badge counts what the page counts as to fix: the backend checks and the runtime packages (PLAY's status line names the same rows). */
  const toFix = $derived(setupIssues(stores).length)

  /** A run is under way: the Console tab's dot says output is coming. */
  const live = $derived(run.state.kind === 'starting' || run.state.kind === 'preparing' || run.state.kind === 'playing')

  let tabs = $state<Partial<Record<Page, HTMLButtonElement>>>({})
  let labels = $state<Partial<Record<Page, HTMLSpanElement>>>({})
  let underline = $state('')
  let strip = $state<HTMLDivElement>()
  let tabRow = $state<HTMLDivElement>()
  let tabScale = $state(1)

  /** The underline sits under the label of the selected tab (not under its badge or dot). */
  function place(): void {
    if (strip && tabRow?.offsetWidth) {
      tabScale = Math.min(1, strip.clientWidth / tabRow.offsetWidth)
    }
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

  $effect(() => {
    if (!strip || !tabRow || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(place)
    observer.observe(strip)
    observer.observe(tabRow)
    return () => observer.disconnect()
  })

  function onkeydown(event: KeyboardEvent, from: Page): void {
    const at = pages.indexOf(from)
    let next: Page | undefined
    if (event.key === 'ArrowRight') next = pages[(at + 1) % pages.length]
    else if (event.key === 'ArrowLeft') next = pages[(at + pages.length - 1) % pages.length]
    else if (event.key === 'Home') next = pages[0]
    else if (event.key === 'End') next = pages[pages.length - 1]
    if (!next) return
    event.preventDefault()
    onnavigate(next)
    tabs[next]?.focus()
  }
</script>

<header
  class="top"
  class:mac
  class:onplay={page === 'play'}
  class:long={LONG.includes(i18n.lang)}
  class:wait={introing && !uiin}
  class:enter={introing && uiin}
  data-tauri-drag-region
>
  <img class="mark" src={logo} alt="Mandy" />
  <!-- data-vt-moves: the tabs travel between PLAY and the other pages, so a press lost to that page change reaches a
       tab only once they stop, or when it was on that same tab before and after (withViewTransition). -->
  <div class="tabs-slot" bind:this={strip} data-tauri-drag-region>
    <div
      class="tabs"
      bind:this={tabRow}
      style:transform={`scale(${tabScale})`}
      role="tablist"
      aria-label={t('top.pages')}
      data-vt-moves
      data-tauri-drag-region
    >
      {#each pages as id (id)}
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
  </div>
  <div class="right" data-tauri-drag-region>
    {#if setup.diagnostic}
      <span class="diag" data-tauri-drag-region>{t('top.diagnostic')}</span>
    {/if}
    {#if onnews}
      <button type="button" class="link" onclick={onnews}>{t('top.news')}</button>
    {/if}
    <button type="button" class="link" title={t('top.discord')} onclick={() => void openDiscord()}>Discord</button>
    <button type="button" class="link coffee" title={t('top.coffee')} aria-label={t('top.coffee')} onclick={() => void openCoffee()}>
      <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <path d="M4 9h13v6a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5zM17 10.5h1.5a2.75 2.75 0 0 1 0 5.5H17M8 3v2.5M12.5 3v2.5" />
      </svg>
      <span class="words">Buy Me a Coffee</span>
    </button>
    <!-- The same window as PC SETUP's help card: what goes and what the player reads first are its own. -->
    <button
      type="button"
      class="link"
      title={t(stores.report.news > 0 ? 'report.news' : 'setup.help.report')}
      aria-label={t(stores.report.news > 0 ? 'report.news' : 'setup.help.report')}
      onclick={() => void stores.report.show(null)}
    >
      {t(stores.report.answered ? 'top.bug_news' : 'top.bug')}{#if stores.report.news > 0}<span class="n" data-testid="report-news">
          {stores.report.news}
        </span>{/if}
    </button>
    <!-- PLAY's headline says its state: here its dot, beside the version. The other pages have both at their foot. -->
    {#if page === 'play'}<StatusChip dot />{/if}
    <UpdatePill version={page === 'play'} />
    <!-- Apart from the rest: a press meant for the news or the update must not close the window. -->
    {#if !mac}<div class="window"><WindowButtons /></div>{/if}
  </div>
</header>

<style>
  /* The sizes below go by the frame's width (`--hundredth`, Shell): vw is the window's, which a zoomed frame is smaller than. */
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
  /* Beside macOS' own buttons. */
  .top.mac {
    padding-left: calc(var(--topbar-pad-left) + 66px);
    padding-right: 20px;
  }
  .top.mac:not(.onplay) .mark {
    left: 88px;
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

  /* What the bar lacks comes from the state's words first (`.right`): the tabs get smaller only after them. */
  .tabs-slot {
    flex: 1 1 auto;
    min-width: 0;
    height: 100%;
    margin-left: clamp(42px, calc(7 * var(--hundredth) - 15px), 78px);
  }
  .tabs {
    width: max-content;
    position: relative;
    display: flex;
    height: 100%;
    align-items: center;
    gap: 2px;
    transform-origin: left center;
    view-transition-name: tabs;
  }
  .onplay .tabs-slot {
    margin-left: 0;
  }
  .tabs button {
    white-space: nowrap;
    flex: none;
    position: relative;
    height: 100%;
    padding: 0 clamp(3px, calc(2.2 * var(--hundredth) - 15px), 14px);
    font-size: clamp(10px, calc(var(--hundredth) + 2px), var(--fs-tab));
    font-weight: var(--fw-label);
    font-stretch: var(--stretch-mid);
    letter-spacing: clamp(0px, calc(0.25 * var(--hundredth) - 2px), var(--tracking-tab));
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
    flex: 0 1000 auto;
    min-width: min-content;
    white-space: nowrap;
    margin-left: auto;
    padding-left: 20px;
    display: flex;
    align-items: center;
    gap: clamp(4px, calc(2 * var(--hundredth) - 7px), 18px);
    height: 100%;
  }
  .right > :global(*) {
    flex: none;
  }
  /* The state's words go first, whole (StatusChip `shows`, their title has them): their dot stays. */
  .right > :global(.chip) {
    flex: 0 1 auto;
    min-width: 0;
    width: auto;
  }
  .link {
    font-size: var(--fs-badge);
    font-weight: var(--fw-label);
    letter-spacing: var(--tracking-badge);
    color: var(--mute);
    padding: 4px 6px;
    border-radius: var(--r-diag);
    transition: color var(--dur-button) ease;
  }
  .coffee {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  /* The cup alone where the bar has no room for its words (they are its title too). */
  @media (max-width: 1399px) {
    .coffee .words {
      display: none;
    }
  }
  .long .tabs button {
    padding: 0 clamp(3px, calc(3.2 * var(--hundredth) - 26px), 14px);
  }
  .long .right {
    gap: clamp(4px, calc(2.8 * var(--hundredth) - 17px), 18px);
  }
  .long .link {
    padding: 4px;
  }
  .link:hover,
  .link:focus-visible {
    color: var(--fg);
  }
  .window {
    align-self: flex-start;
    margin-left: 12px;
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
