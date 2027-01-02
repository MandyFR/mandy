<script lang="ts">
  import { onMount } from 'svelte'
  import type { ModSetting, ModSheet } from '../../lib/backend/types'
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { isNumber, isOn, kindOf, switched } from '../../lib/state/modSettings'
  import Button from '../../lib/ui/Button.svelte'
  import Switch from '../../lib/ui/Switch.svelte'

  /** The settings of a mod, from its own .ini files, under its row. Nothing is written before "Save". */
  let { name, files }: { name: string; files: string[] } = $props()

  const { mods } = useStores()

  let sheets = $state.raw<ModSheet[] | null>(null)
  /** What was changed and is not saved, by the file and the setting's place in it. */
  let drafts = $state<Record<string, string>>({})

  const blocked = $derived(mods.blocked !== null)
  const keyOf = (sheet: ModSheet, at: number): string => `${sheet.path}|${at}`

  const changesOf = (sheet: ModSheet): ModSetting[] =>
    sheet.entries.flatMap((entry, at) => {
      const value = drafts[keyOf(sheet, at)]
      return value === undefined || value === entry.value ? [] : [{ ...entry, value }]
    })
  const changed = $derived(sheets?.some((sheet) => changesOf(sheet).length > 0) ?? false)
  /** A number that is no number is not sent. */
  const wrong = (entry: ModSetting, value: string): boolean => kindOf(entry) === 'number' && !isNumber(value.trim())
  const sendable = $derived(
    sheets?.every((sheet) => sheet.entries.every((entry, at) => !wrong(entry, drafts[keyOf(sheet, at)] ?? entry.value))) ??
      false,
  )

  async function load(): Promise<void> {
    sheets = (await mods.settingsOf(name, files)) ?? []
    drafts = {}
  }

  async function save(): Promise<void> {
    for (const sheet of sheets ?? []) {
      const changes = changesOf(sheet).map((entry) => ({ ...entry, value: entry.value.trim() }))
      // What was typed stays when one is refused.
      if (changes.length > 0 && !(await mods.saveSettings(name, files, sheet, changes))) return
    }
    await load()
  }

  onMount(() => {
    void load()
  })
</script>

<section aria-label={t('mods.settings.of', { name })}>
  {#if sheets === null}
    <p role="status">{t('mods.settings.loading')}</p>
  {:else if sheets.length === 0}
    <p>{t('mods.settings.none')}</p>
  {:else}
    <p>{t('mods.settings.note')}</p>
    {#each sheets as sheet, n (sheet.path)}
      <h4>{sheet.path}</h4>
      {#each sheet.entries as entry, at (at)}
        {@const key = keyOf(sheet, at)}
        {@const value = drafts[key] ?? entry.value}
        {@const label = entry.section ? `${entry.section}: ${entry.key}` : entry.key}
        {#if entry.section && entry.section !== sheet.entries[at - 1]?.section}<h5>{entry.section}</h5>{/if}
        <div class="one" class:draft={value !== entry.value}>
          <span aria-hidden="true">{entry.key}</span>
          {#if kindOf(entry) === 'switch'}
            <Switch
              {label}
              checked={isOn(value)}
              disabled={blocked}
              onchange={() => (drafts[key] = switched(value))}
            />
          {:else}
            <input
              type="text"
              id="setting-{n}-{at}"
              class:number={kindOf(entry) === 'number'}
              inputmode={kindOf(entry) === 'number' ? 'decimal' : 'text'}
              maxlength="1024"
              spellcheck="false"
              autocomplete="off"
              aria-label={label}
              aria-invalid={wrong(entry, value)}
              disabled={blocked}
              {value}
              oninput={(event) => (drafts[key] = event.currentTarget.value)}
            />
          {/if}
        </div>
      {/each}
    {/each}
    <div class="acts">
      <Button variant="ghost" small disabled={!changed} onclick={() => (drafts = {})}>
        {t('mods.settings.discard')}
      </Button>
      <Button variant="primary" small disabled={blocked || !changed || !sendable} onclick={() => void save()}>
        {t('mods.settings.save')}
      </Button>
    </div>
  {/if}
</section>

<style>
  section {
    padding: 10px 14px 12px 16px;
    border-top: 1px solid var(--row-line);
    background: var(--ui-field);
  }
  p {
    font-size: var(--fs-hint);
    line-height: 1.4;
    color: var(--mute);
  }
  h4 {
    margin: 10px 0 2px;
    font-family: var(--font-mono);
    font-size: var(--fs-tiny);
    font-weight: var(--fw-medium);
    color: var(--mute);
    overflow-wrap: anywhere;
  }
  h5 {
    margin: 8px 0 2px;
    font-size: var(--fs-hint);
    font-weight: var(--fw-semi);
  }
  .one {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    min-height: 32px;
    font-size: var(--fs-control);
  }
  .one > span {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .draft > span {
    font-weight: var(--fw-semi);
  }
  input {
    flex: none;
    width: 46%;
    height: 26px;
    padding: 0 9px;
    font: inherit;
    font-size: var(--fs-hint);
    color: var(--fg);
    background: var(--ui-field);
    border: 1px solid var(--line);
    border-radius: var(--r-bar);
  }
  input.number {
    width: 96px;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  input[aria-invalid='true'] {
    border-color: var(--bad);
  }
  .acts {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 10px;
  }
</style>
