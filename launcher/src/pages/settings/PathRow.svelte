<script lang="ts">
  import { t, type MessageId } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { PATH_FIELDS } from '../../lib/settings/fields'
  import type { LayoutRow } from '../../lib/settings/layout'
  import Button from '../../lib/ui/Button.svelte'
  import { useTouch } from './saveContext'
  import { messageOf } from '../../lib/util'

  let { row }: { row: LayoutRow } = $props()

  const { settings, dialogs, notices } = useStores()
  const touch = useTouch()

  // A folder, or a file with an extension; the filter names are written out so that `pnpm i18n` sees every id.
  const FILTER: Record<string, MessageId> = {
    exe: 'settings.path.filter.exe',
    ini: 'settings.path.filter.ini',
    dll: 'settings.path.filter.dll',
  }

  /** The path key and what the picker asks for. The custom MFG Unlocker DLL is a launch option checked as a path. */
  const spec = $derived.by(() => {
    const { source } = row
    if (source.kind === 'path') {
      const field = PATH_FIELDS.find((f) => f.key === source.key)
      return { key: source.key, ext: field?.ext, optional: field?.optional ?? false }
    }
    return { key: 'mfgUnlocker' as const, ext: 'dll', optional: true }
  })

  const value = $derived(
    spec.key === 'mfgUnlocker' ? settings.config.launch.mfgUnlocker : settings.config.paths[spec.key],
  )
  // The backend's refusal of a folder stays in the store until a good one replaces it; the DLL has none there.
  let dllError = $state<string | null>(null)
  const error = $derived(spec.key === 'mfgUnlocker' ? dllError : (settings.pathErrors[spec.key] ?? null))

  // The text in the field: the stored path, until the player types. `sent` is what was last handed over, so Enter and
  // the blur that follows it send once; typing again clears it.
  let draft = $derived(value)
  let sent: string | null = null

  /** The saves of this row run one after the other: the last one asked for is the last one applied. */
  let queue: Promise<void> = Promise.resolve()

  /** Hands one path over (the answer comes after the saves asked for before it). */
  function save(path: string): Promise<void> {
    sent = path
    const run = queue.then(() => apply(path))
    queue = run.catch(() => {})
    return run
  }

  async function apply(path: string): Promise<void> {
    // The path may have become the stored one while this save waited its turn.
    if (path === value) return
    const refused = await settings.setPath(spec.key, path)
    if (spec.key === 'mfgUnlocker') dllError = refused
    // "Saved" is for a path that was kept and written: a refusal or a failed write has its own message.
    if (refused === null && settings.error === null) touch(true)
  }

  /** Enter or leaving the field: a changed path is checked and kept (or refused, with the reason under the row). */
  function commit(): void {
    const typed = draft.trim()
    if (typed === value || typed === sent) return
    void save(typed)
  }

  function onkeydown(event: KeyboardEvent): void {
    if (event.key === 'Enter') {
      event.preventDefault()
      commit()
    } else if (event.key === 'Escape' && draft !== value) {
      // A path being typed: Escape puts the stored one back (and is not the page's or a drawer's to take).
      event.preventDefault()
      event.stopPropagation()
      draft = value
      sent = null
    }
  }

  async function pick(): Promise<void> {
    let picked: string | null
    try {
      if (spec.ext) {
        const name = FILTER[spec.ext]
        const files = await dialogs.pickFiles([{ name: name ? t(name) : spec.ext, extensions: [spec.ext] }])
        picked = files[0] ?? null
      } else {
        picked = await dialogs.pickFolder(value || undefined, t('settings.path.pick_folder'))
      }
    } catch (error) {
      // The dialog itself failed (not a cancel): say so, the way the other settings failures do.
      notices.push({
        tone: 'error',
        title: t('settings.path.pick_failed'),
        body: messageOf(error),
      })
      return
    }
    if (picked) await save(picked)
  }
</script>

<div class="path-cell">
  <span class="path">
    <span class="pd" class:off={!value} class:bad={!!error}></span>
    <input
      type="text"
      class="field"
      aria-label={t(row.label)}
      placeholder={t('settings.path.not_set')}
      title={value}
      spellcheck="false"
      bind:value={draft}
      oninput={() => (sent = null)}
      {onkeydown}
      onblur={commit}
    />
    <Button variant="ghost" small onclick={() => void pick()}>
      {value ? t('settings.path.change') : t('settings.path.browse')}
    </Button>
    {#if spec.optional && value}
      <Button variant="ghost" small onclick={() => void save('')}>{t('settings.path.clear')}</Button>
    {/if}
  </span>
  {#if error}
    <p class="err" role="alert">{error}</p>
  {/if}
</div>

<style>
  .path-cell {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 4px;
  }
  .path {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .field {
    width: var(--path-field-w);
    height: var(--button-h-small);
    padding: 0 10px;
    border-radius: var(--r-control);
    background: var(--ui-field);
    box-shadow: inset 0 0 0 1px var(--line);
    text-overflow: ellipsis;
    font: var(--fw-medium) var(--fs-hint) var(--font-mono);
    color: var(--mute);
  }
  .field:focus {
    color: var(--fg);
  }
  .field::placeholder {
    color: var(--sub);
  }
  .pd {
    width: 7px;
    height: 7px;
    border-radius: var(--r-round);
    background: var(--ok);
    flex: none;
  }
  .pd.off {
    background: var(--sub);
  }
  .pd.bad {
    background: var(--bad);
  }
  .err {
    max-width: 360px;
    font-size: var(--fs-hint);
    color: var(--bad);
    text-align: right;
  }
</style>
