<script lang="ts">
  import { t, type MessageId } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import Select from '../../lib/ui/Select.svelte'
  import Card from '../setup/Card.svelte'

  /** The backend's name for the profile there is from the start: it cannot be renamed nor deleted. */
  const DEFAULT = 'Default'

  const { mods } = useStores()

  const profiles = $derived(mods.report?.profiles ?? null)
  const disabled = $derived(mods.blocked !== null)
  const options = $derived(
    [DEFAULT, ...[...(profiles?.saved ?? []), profiles?.active ?? DEFAULT].filter((name) => name !== DEFAULT)]
      .sort((a, b) => Number(b === DEFAULT) - Number(a === DEFAULT) || a.localeCompare(b))
      .map((name) => ({ value: name, label: name === DEFAULT ? t('mods.profile.default') : name })),
  )

  /** What the card asks before it is done: a name, or whether to delete. */
  let asking = $state<'create' | 'rename' | 'delete' | null>(null)
  let name = $state('')

  // Written out in full so that `pnpm i18n` sees every id.
  const DO: Record<'create' | 'rename' | 'delete', MessageId> = {
    create: 'mods.profile.create',
    rename: 'mods.profile.rename',
    delete: 'mods.profile.delete',
  }

  function ask(what: 'create' | 'rename' | 'delete'): void {
    asking = what
    name = what === 'rename' ? (profiles?.active ?? '') : ''
  }

  async function answer(): Promise<void> {
    if (asking === null) return
    const done = await mods.profile(asking === 'delete' ? { kind: 'delete' } : { kind: asking, name })
    if (done) asking = null
  }

  /** The field is there because the player asked for it: the keyboard goes to it. */
  function focus(field: HTMLInputElement): void {
    field.focus()
    field.select()
  }
</script>

<Card title={t('mods.profile.title')}>
  {#if !profiles}
    {#if mods.report}<p class="note warn">{t('mods.profile.unreadable')}</p>{/if}
  {:else if profiles.pending}
    <p class="note warn" role="alert">{t('mods.profile.interrupted')}</p>
    <div class="acts">
      <Button variant="primary" small {disabled} onclick={() => void mods.profile({ kind: 'restore' })}>
        {t('mods.profile.restore')}
      </Button>
    </div>
  {:else}
    {#if asking !== null}
      <!-- Enter in the field answers too. -->
      <form
        onsubmit={(event) => {
          event.preventDefault()
          void answer()
        }}
      >
        {#if asking === 'delete'}
          <p class="note">{t('mods.profile.delete_ask', { name: profiles.active })}</p>
        {:else}
          <input
            type="text"
            maxlength="40"
            aria-label={t('mods.profile.name')}
            placeholder={t('mods.profile.name')}
            bind:value={name}
            {@attach focus}
          />
        {/if}
        <div class="acts">
          <Button
            variant="primary"
            small
            disabled={disabled || (asking !== 'delete' && name.trim() === '')}
            onclick={() => void answer()}
          >
            {t(DO[asking])}
          </Button>
          <Button variant="ghost" small onclick={() => (asking = null)}>{t('mods.profile.cancel')}</Button>
        </div>
      </form>
    {:else}
      <fieldset {disabled}>
        <Select
          label={t('mods.profile.title')}
          {options}
          value={profiles.active}
          onchange={(picked) => void mods.profile({ kind: 'select', name: picked })}
        />
      </fieldset>
      <div class="acts">
        <Button variant="ghost" small {disabled} onclick={() => ask('create')}>{t('mods.profile.new')}</Button>
        {#if profiles.active !== DEFAULT}
          <Button variant="ghost" small {disabled} onclick={() => ask('rename')}>{t('mods.profile.rename')}</Button>
          <Button variant="ghost" small {disabled} onclick={() => ask('delete')}>{t('mods.profile.delete')}</Button>
        {/if}
      </div>
    {/if}
    <p class="note">{t('mods.profile.body')}</p>
  {/if}
</Card>

<style>
  fieldset {
    border: 0;
    margin: 0;
    padding: 0;
    min-width: 0;
  }
  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 8px 0;
  }
  input {
    width: 100%;
    padding: 7px 10px;
    font: inherit;
    font-size: var(--fs-hint);
    color: var(--fg);
    background: var(--ui-field);
    border: 1px solid var(--line);
    border-radius: var(--r-bar);
  }
  .note {
    font-size: var(--fs-hint);
    line-height: 1.45;
    color: var(--sub);
  }
  .note.warn {
    color: var(--warn);
  }
</style>
