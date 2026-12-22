<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import Button from '../../lib/ui/Button.svelte'
  import type { HelpTopic } from './help.svelte'

  /** What the row the player is on does, its default, and the way back to it. */
  let { topic }: { topic: HelpTopic } = $props()

  const help = $derived(topic.current)
</script>

{#if help}
  <aside class="card" aria-label={t('settings.help.label')} data-testid="help-card">
    <h3>{help.title}</h3>
    {#if help.text}<p>{help.text}</p>{/if}
    {#if help.facts.length > 0 || help.byDefault !== null}
      <dl>
        {#each help.facts as fact (fact.label)}
          <div>
            <dt>{fact.label}</dt>
            <dd>{fact.value}</dd>
          </div>
        {/each}
        {#if help.byDefault !== null}
          <div>
            <dt>{t('settings.help.default')}</dt>
            <dd>{help.byDefault}</dd>
          </div>
        {/if}
      </dl>
    {/if}
    {#if help.reset}
      <Button variant="ghost" small onclick={help.reset}>{t('settings.help.reset')}</Button>
    {/if}
  </aside>
{/if}

<style>
  .card {
    padding: 14px 16px 15px;
    border-radius: var(--r-panel);
    background: var(--surface-profile);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  h3 {
    font-size: var(--fs-card-title);
    font-weight: var(--fw-bold);
    line-height: 20px;
  }
  p {
    margin-top: 4px;
    font-size: var(--fs-control);
    line-height: 18px;
    color: var(--mute);
  }
  dl {
    margin-top: 10px;
  }
  dl div {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    padding: 7px 0;
    border-top: 1px solid var(--row-line);
    font-size: var(--fs-control);
  }
  dt {
    color: var(--mute);
  }
  dd {
    margin: 0;
    text-align: right;
    font-weight: var(--fw-bold);
  }
  .card :global(.btn) {
    margin-top: 5px;
  }
</style>
