<script lang="ts">
  import { tick } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'

  /** The order the game loads the mods' files in. What it does not decide is said below, with who does. */
  const { mods } = useStores()

  const order = $derived(mods.report?.order ?? null)
  const disabled = $derived(mods.blocked !== null)
  let list: HTMLOListElement | undefined = $state()
  /** What was moved, for who does not see it move. */
  let said = $state('')

  async function move(at: number, by: 1 | -1): Promise<void> {
    if (!order) return
    const names = order.rows.map((row) => row.name)
    const [name] = names.splice(at, 1)
    const title = order.rows[at]?.title ?? ''
    if (name === undefined) return
    names.splice(at + by, 0, name)
    if (!(await mods.saveOrder(names))) return
    said = t('mods.order.moved', { name: title, place: String(at + by + 1), count: String(names.length) })
    await tick()
    // The focus goes with the mod, to its other button at either end.
    const buttons = list?.children[at + by]?.querySelectorAll<HTMLButtonElement>('button')
    const wanted = by < 0 ? buttons?.[0] : buttons?.[1]
    ;(wanted?.disabled ? (by < 0 ? buttons?.[1] : buttons?.[0]) : wanted)?.focus()
  }
</script>

{#if order}
  <section aria-label={t('mods.nav.order')}>
    <div class="head">
      <div>
        <h3>{t('mods.nav.order')}</h3>
        <p>{t('mods.order.body')}</p>
      </div>
      {#if order.own}
        <Button variant="ghost" small {disabled} onclick={() => void mods.saveOrder(null)}>
          {t('mods.order.reset')}
        </Button>
      {/if}
    </div>
    {#if order.rows.length > 0}
      <ol bind:this={list}>
        {#each order.rows as row, at (row.name)}
          <li class:off={!row.on}>
            <span class="place tnum" aria-hidden="true">{at + 1}</span>
            <span class="what">
              {row.title}
              {#if row.title !== row.name || !row.on}
                <span class="how">
                  {row.title === row.name ? '' : row.name}{row.title !== row.name && !row.on ? ' · ' : ''}{row.on
                    ? ''
                    : t('mods.state.off')}
                </span>
              {/if}
            </span>
            <button
              type="button"
              aria-label={t('mods.order.up', { name: row.title })}
              disabled={disabled || at === 0}
              onclick={() => void move(at, -1)}
            >
              <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M5 12l5-5 5 5" /></svg>
            </button>
            <button
              type="button"
              aria-label={t('mods.order.down', { name: row.title })}
              disabled={disabled || at === order.rows.length - 1}
              onclick={() => void move(at, 1)}
            >
              <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M5 8l5 5 5-5" /></svg>
            </button>
          </li>
        {/each}
      </ol>
    {:else}
      <p class="none">{t('mods.order.none')}</p>
    {/if}
    <p class="said" role="status">{said}</p>
    {#if order.first.length + order.hosted.length > 0}
      <ul>
        {#each order.first as row (row.name)}
          <li>
            <span class="what">{row.title}<span class="how">{t('mods.order.first')}</span></span>
          </li>
        {/each}
        {#each order.hosted as one, n (n)}
          <li>
            <span class="what">{one.title}<span class="how">{t('mods.order.hosted', { host: one.host })}</span></span>
          </li>
        {/each}
      </ul>
    {/if}
  </section>
{/if}

<style>
  section {
    padding: 12px 0 0;
    overflow: hidden;
    background: var(--panel);
    backdrop-filter: var(--blur-panel);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-panel);
  }
  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 14px;
    padding: 0 14px 10px 16px;
  }
  h3 {
    font-size: var(--fs-notice-title);
    font-weight: var(--fw-bold);
    line-height: 20px;
  }
  .head p,
  .none {
    margin-top: 2px;
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--mute);
  }
  .none {
    padding: 0 16px 12px;
  }
  ol,
  ul {
    margin: 0;
    padding: 0;
  }
  li {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 40px;
    padding: 6px 14px 6px 16px;
    border-top: 1px solid var(--row-line);
    list-style: none;
    font-size: var(--fs-row);
  }
  .off .what {
    color: var(--mute);
  }
  .place {
    flex: none;
    min-width: 20px;
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  .what {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .how {
    display: block;
    font-size: var(--fs-hint);
    line-height: 1.35;
    color: var(--mute);
  }
  button {
    flex: none;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: var(--r-button);
  }
  button:hover:not(:disabled) {
    background: var(--ui-hover);
  }
  button:disabled {
    opacity: 0.35;
  }
  svg {
    width: 18px;
    height: 18px;
    fill: none;
    stroke: var(--fg);
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .said {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }
</style>
