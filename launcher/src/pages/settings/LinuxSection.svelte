<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { messageOf } from '../../lib/util'
  import Button from '../../lib/ui/Button.svelte'
  import Segmented from '../../lib/ui/Segmented.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import { useTouch } from './saveContext'

  const { hardware, settings, dialogs, notices } = useStores()
  const touch = useTouch()

  const isLinux = $derived(hardware.current?.platform === 'linux')
  const runner = $derived((settings.config.launch.linuxRunner ?? 'auto') as 'auto' | 'umu' | 'proton' | 'wine')
  const gamemode = $derived(Boolean(settings.config.launch.useGamemode))
  const winePrefix = $derived(settings.config.paths.winePrefix ?? '')
  const protonPath = $derived(settings.config.paths.protonPath ?? '')

  let prefixDraft = $derived(winePrefix)
  let protonDraft = $derived(protonPath)
  let prefixError = $derived(settings.pathErrors.winePrefix ?? null)
  let protonError = $derived(settings.pathErrors.protonPath ?? null)

  const runnerOptions = $derived([
    { value: 'auto' as const, label: t('settings.linux.runner.option.auto') },
    { value: 'umu' as const, label: 'umu-run' },
    { value: 'proton' as const, label: 'Proton' },
    { value: 'wine' as const, label: 'Wine' },
  ])

  function setRunner(value: 'auto' | 'umu' | 'proton' | 'wine'): void {
    settings.setLaunch('linuxRunner', value)
    touch()
  }

  function setGamemode(value: boolean): void {
    settings.setLaunch('useGamemode', value)
    touch()
  }

  async function savePath(key: 'winePrefix' | 'protonPath', value: string): Promise<void> {
    const trimmed = value.trim()
    const current = key === 'winePrefix' ? winePrefix : protonPath
    if (trimmed === current) return
    const refused = await settings.setPath(key, trimmed)
    if (refused === null && settings.error === null) touch(true)
  }

  async function pickFolder(key: 'winePrefix' | 'protonPath', current: string): Promise<void> {
    try {
      const picked = await dialogs.pickFolder(current || undefined, t('settings.path.pick_folder'))
      if (picked) await savePath(key, picked)
    } catch (error) {
      notices.push({
        tone: 'error',
        title: t('settings.path.pick_failed'),
        body: messageOf(error),
      })
    }
  }
</script>

{#if isLinux}
  <div class="sec" data-testid="linux-section">
    <h3>{t('settings.linux.section')}</h3>

    <div class="row" class:mod={runner !== 'auto'} data-row="linuxRunner">
      <div class="l">
        <b>{t('settings.linux.runner.label')}</b>
        <span>{t('settings.linux.runner.hint')}</span>
      </div>
      <div class="ctl">
        <Segmented
          label={t('settings.linux.runner.label')}
          options={runnerOptions}
          value={runner}
          onchange={setRunner}
        />
      </div>
    </div>

    <div class="row" data-row="protonPath">
      <div class="l">
        <b>{t('settings.linux.protonPath.label')}</b>
        <span>{t('settings.linux.protonPath.hint')}</span>
      </div>
      <div class="ctl path-cell">
        <span class="path">
          <span class="pd" class:off={!protonPath} class:bad={!!protonError}></span>
          <input
            type="text"
            class="field"
            aria-label={t('settings.linux.protonPath.label')}
            placeholder={t('settings.linux.protonPath.auto')}
            title={protonPath}
            spellcheck="false"
            bind:value={protonDraft}
            onblur={() => void savePath('protonPath', protonDraft)}
            onkeydown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault()
                void savePath('protonPath', protonDraft)
              }
            }}
          />
          <Button variant="ghost" small onclick={() => void pickFolder('protonPath', protonPath)}>
            {protonPath ? t('settings.path.change') : t('settings.path.browse')}
          </Button>
          {#if protonPath}
            <Button variant="ghost" small onclick={() => void savePath('protonPath', '')}>
              {t('settings.path.clear')}
            </Button>
          {/if}
        </span>
        {#if protonError}
          <p class="err" role="alert">{protonError}</p>
        {/if}
      </div>
    </div>

    <div class="row" data-row="winePrefix">
      <div class="l">
        <b>{t('settings.linux.winePrefix.label')}</b>
        <span>{t('settings.linux.winePrefix.hint')}</span>
      </div>
      <div class="ctl path-cell">
        <span class="path">
          <span class="pd" class:off={!winePrefix} class:bad={!!prefixError}></span>
          <input
            type="text"
            class="field"
            aria-label={t('settings.linux.winePrefix.label')}
            placeholder={t('settings.path.not_set')}
            title={winePrefix}
            spellcheck="false"
            bind:value={prefixDraft}
            onblur={() => void savePath('winePrefix', prefixDraft)}
            onkeydown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault()
                void savePath('winePrefix', prefixDraft)
              }
            }}
          />
          <Button variant="ghost" small onclick={() => void pickFolder('winePrefix', winePrefix)}>
            {winePrefix ? t('settings.path.change') : t('settings.path.browse')}
          </Button>
        </span>
        {#if prefixError}
          <p class="err" role="alert">{prefixError}</p>
        {/if}
      </div>
    </div>

    <div class="row" class:mod={gamemode} data-row="useGamemode">
      <div class="l">
        <b>{t('settings.linux.gamemode.label')}</b>
        <span>{t('settings.linux.gamemode.hint')}</span>
      </div>
      <div class="ctl">
        <Switch label={t('settings.linux.gamemode.label')} checked={gamemode} onchange={setGamemode} />
      </div>
    </div>
  </div>
{/if}

<style>
  .row {
    position: relative;
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 18px;
    min-height: var(--row-min-h);
    border-top: 1px solid var(--line);
    padding: 8px 0;
  }
  .l {
    min-width: 0;
  }
  .l b {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-row);
    font-weight: var(--fw-label);
  }
  .l span {
    display: block;
    font-size: var(--fs-hint);
    color: var(--mute);
    margin-top: 1px;
  }
  .row.mod .l b::after {
    content: '';
    width: 6px;
    height: 6px;
    border-radius: var(--r-round);
    background: var(--pink);
  }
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
