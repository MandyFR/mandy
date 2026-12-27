<script lang="ts">
  import type { ModRelease, ModStatus } from '../../lib/backend/types'
  import { formatBytes } from '../../lib/i18n/format'
  import { i18n, t, type MessageId } from '../../lib/i18n/index.svelte'
  import {
    WAITS_TEXT,
    clashLines,
    comesWith,
    dependantsOf,
    describe,
    keyText,
    lackOf,
    modRow,
    namesOf,
    unknownBase,
  } from '../../lib/state/modsView'
  import Button from '../../lib/ui/Button.svelte'

  /** All there is to know of the mod chosen in the list, before installing it and after. */
  let {
    mod,
    all,
    ask,
    pointed,
    step,
    working,
    disabled,
    release,
    oninstall,
    onmend,
    onremove,
    onadopt,
    oncancel,
    onopen,
    oncheck,
  }: {
    mod: ModStatus
    /** The page's mods: what this one runs on, and what runs on it. */
    all: ModStatus[]
    /** The question the card asks before the change is made; null while it asks none. */
    ask: 'install' | 'remove' | null
    /** The main button is the next one to press: it stands out. */
    pointed: boolean
    /** The mod being installed for this one now; null when none is, or when it is this one. */
    step: ModStatus | null
    working: boolean
    disabled: boolean
    /** Its latest release, once asked for. */
    release: ModRelease | 'checking' | null
    oninstall: () => void
    /** Installs, or turns on, what the mod runs on. */
    onmend: () => void
    onremove: () => void
    /** The mod was put there by hand: from now on the launcher looks after it. */
    onadopt: () => void
    /** The answer to `ask` is no. */
    oncancel: () => void
    onopen: () => void
    oncheck: () => void
  } = $props()

  const row = $derived(modRow(mod))
  /** The names of the mods that bring what this one lacks; empty when nothing is missing. */
  const names = $derived(namesOf(mod.missingMods, all))
  /** The launcher sees to those too, with one press. */
  const others = $derived(comesWith(mod, all))
  const lack = $derived(lackOf(mod, all))
  const base = $derived(unknownBase(mod, all))
  const clashes = $derived(clashLines(mod, all))

  /** The mod is there, and the launcher has none newer to offer: is there one on its page? */
  const checkable = $derived(mod.state !== 'notInstalled' && mod.state !== 'update')
  const found = $derived(
    release === null || release === 'checking'
      ? null
      : t(
          release.newer === null ? 'mods.release.other' : release.newer ? 'mods.release.newer' : 'mods.release.latest',
          { tag: release.tag },
        ),
  )

  // Written out in full so that `pnpm i18n` sees every id.
  const PRIMARY: Record<NonNullable<typeof row.primary>, MessageId> = {
    install: 'mods.action.install',
    update: 'mods.action.update',
    repair: 'mods.action.repair',
  }

  const main = $derived.by((): string => {
    if (working) return t('mods.working')
    if (row.primary === 'install' && others.length > 0) return t('mods.action.install_with', { name: names })
    return row.primary ? t(PRIMARY[row.primary]) : ''
  })

  const facts = $derived(
    [
      mod.key ? { label: t('mods.fact.key'), value: keyText(mod.key, t) } : null,
      names && !lack ? { label: t('mods.fact.needs'), value: names } : null,
      mod.withdrawn
        ? null
        : {
            label: t('mods.fact.tried'),
            value: mod.tried ? t('mods.fact.tried_yes', { version: mod.tried }) : t('mods.fact.tried_no'),
          },
    ].filter((fact) => fact !== null),
  )

  /** Who made it, and the version that is there or would be; from one to the other when there is an update. */
  const made = $derived(
    [
      t('mods.by', { author: mod.author }),
      mod.state === 'update' && mod.installedVersion
        ? `${mod.installedVersion} → ${mod.version}`
        : (mod.installedVersion ?? mod.version),
      formatBytes(mod.size),
      mod.licence,
    ]
      .filter(Boolean)
      .join(' · '),
  )
</script>

<section class="card" class:pointed aria-label={mod.name} data-testid="mod-card" tabindex="-1">
  <h3>{mod.name}</h3>
  <p class="made">{made}</p>
  {#if ask}
    <div class="ask" role="group" aria-label={mod.name} data-testid="mod-ask">
      {#if ask === 'install'}
        <p id="mod-ask">{t('mods.ask.untried')}</p>
        {#if others.length > 0}<p>{t('mods.ask.with', { name: names })}</p>{/if}
      {:else}
        <p id="mod-ask">
          {t('mods.ask.needed', {
            names: dependantsOf(mod, all)
              .map((other) => other.name)
              .join(', '),
          })}
        </p>
      {/if}
      <div class="acts">
        {#if ask === 'install'}
          <Button variant="primary" small describedby="mod-ask" disabled={disabled || working} onclick={oninstall}>
            {t('mods.ask.yes')}
          </Button>
        {:else}
          <Button variant="danger" small describedby="mod-ask" disabled={disabled || working} onclick={onremove}>
            {t('mods.ask.remove')}
          </Button>
        {/if}
        <Button variant="ghost" small onclick={oncancel}>{t('mods.ask.no')}</Button>
      </div>
    </div>
  {/if}
  <p class="about">{describe(mod.description, i18n.lang)}</p>
  {#if row.waiting && mod.waits}
    <p class="wait">{t(WAITS_TEXT[mod.waits])}</p>
  {/if}
  {#if mod.state === 'byHand'}
    <p class="wait">{t('mods.by_hand')}</p>
  {:else if base}
    <p class="wait">{t('mods.base_by_hand', { name: base.name })}</p>
  {/if}
  {#if lack}
    <p class="warn">
      {t(lack.how === 'off' ? 'mods.broken.off' : 'mods.broken.missing', { name: lack.names })}
    </p>
  {:else if mod.missingNeeds.length > 0 && !names}
    <p class="warn">{t('mods.needs', { files: mod.missingNeeds.join(', ') })}</p>
  {/if}
  {#if mod.caution}
    <p class="warn">{describe(mod.caution, i18n.lang)}</p>
  {/if}
  {#if mod.state === 'changed' && mod.changed.length > 0}
    <p class="warn">{t('mods.changed_files', { files: mod.changed.join(', ') })}</p>
  {/if}

  {#if step}
    <p class="wait" role="status">{t('mods.step', { name: step.name })}</p>
  {/if}

  {#if !ask}
    <div class="acts">
      {#if lack && others.length > 0}
        <Button variant="primary" small disabled={disabled || working} onclick={onmend}>
          {working
            ? t('mods.working')
            : t(lack.how === 'off' ? 'mods.action.turn_on' : 'mods.action.install_other', { name: lack.names })}
        </Button>
      {/if}
      {#if row.primary}
        <Button
          variant={lack && others.length > 0 ? 'ghost' : 'primary'}
          small
          disabled={disabled || working}
          onclick={oninstall}
        >
          {main}
        </Button>
      {/if}
      {#if row.removable}
        <Button variant="ghost" small disabled={disabled || working} onclick={onremove}>
          {t('mods.action.remove')}
        </Button>
      {/if}
      {#if mod.state === 'byHand' && mod.files.length > 0}
        <Button variant="ghost" small disabled={disabled || working} onclick={onadopt}>
          {t('mods.import.adopt')}
        </Button>
      {/if}
      <Button variant="ghost" small onclick={onopen}>{t('mods.action.page')}</Button>
    </div>
  {/if}

  {#each clashes as line (line.id + line.name)}
    <p class="note">{t(line.id, { keys: line.keys.map((key) => keyText(key, t)).join(', '), name: line.name })}</p>
  {/each}
  {#if mod.latest && !mod.withdrawn}
    <p class="note">{t('mods.latest', { version: mod.version, latest: mod.latest })}</p>
  {/if}

  <dl>
    {#each facts as fact (fact.label)}
      <div>
        <dt>{fact.label}</dt>
        <dd>{fact.value}</dd>
      </div>
    {/each}
  </dl>
  {#if found}
    <p class="release" role="status">{found}</p>
  {:else if checkable}
    <button type="button" class="newer" disabled={release === 'checking'} onclick={oncheck}>
      {t(release === 'checking' ? 'mods.release.checking' : 'mods.action.check')}
    </button>
  {/if}
</section>

<style>
  .card {
    padding: 14px 16px 12px;
    border-radius: var(--r-panel);
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    box-shadow: var(--shadow-panel);
  }
  h3 {
    font-size: var(--fs-card-title);
    font-weight: var(--fw-bold);
    line-height: 20px;
  }
  p {
    margin-top: 5px;
    font-size: var(--fs-control);
    line-height: 1.45;
    color: var(--mute);
  }
  .made {
    margin-top: 1px;
    font-size: var(--fs-hint);
    color: var(--sub);
    overflow-wrap: anywhere;
    font-variant-numeric: tabular-nums;
  }
  .wait {
    padding-left: 10px;
    border-left: 2px solid var(--ui-ghost-line);
    color: var(--fg);
  }
  .warn {
    color: var(--warn);
  }
  /* Good to know, once the change is decided or made: its keys, a newer version. */
  .note {
    margin: 0 0 6px;
    font-size: var(--fs-hint);
  }
  /* The question took the buttons' place, over the text. */
  .about + .note,
  .about + dl {
    margin-top: 10px;
  }
  .pointed :global(.btn.primary) {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .card:focus-visible {
    outline: var(--focus-ring);
    outline-offset: -2px;
  }
  .ask {
    margin: 12px 0 10px;
    padding: 6px 12px 10px;
    border-radius: var(--r-callout);
    background: var(--ui-field);
  }
  .ask p {
    color: var(--fg);
  }
  .ask .acts {
    margin: 9px 0 0;
  }
  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 12px 0 10px;
  }
  dl {
    margin: 0;
  }
  dl div {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 14px;
    padding: 5px 0;
    border-top: 1px solid var(--row-line);
    font-size: var(--fs-hint);
  }
  dt {
    flex: none;
    color: var(--mute);
  }
  dd {
    margin: 0;
    min-width: 0;
    text-align: right;
    overflow-wrap: anywhere;
    font-weight: var(--fw-semi);
    font-variant-numeric: tabular-nums;
  }
  .release {
    color: var(--fg);
  }
  .newer {
    margin-top: 4px;
    padding: 0;
    font-size: var(--fs-hint);
    color: var(--mute);
    text-decoration: underline;
    text-decoration-color: var(--ui-ghost-line);
    text-underline-offset: 3px;
  }
  .newer:hover:not(:disabled) {
    color: var(--fg);
  }
  .newer:disabled {
    text-decoration: none;
    cursor: default;
  }
</style>
