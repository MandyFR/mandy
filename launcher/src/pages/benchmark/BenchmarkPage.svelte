<script lang="ts">
  import { onMount } from 'svelte'
  import type { BenchmarkOverview, BenchmarkRun, BenchmarkSummary, BenchmarkVariant } from '../../lib/backend/types'
  import { LOCALES, i18n, t, type MessageId } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import { messageOf } from '../../lib/util'

  const { commands, settings, setup } = useStores()
  const tracks = [
    'virage-reference',
    'atlantic',
    'atlantic-day-night',
    'abismo-key-road',
    'vice-city-downtown-1',
    'atlantic-coast',
    'port-gellhorn-road',
    'jason-house',
    'fast-drive',
    'emerald-spring',
  ]
  const fields: { key: keyof BenchmarkVariant; label: MessageId; choices: string[] }[] = [
    {
      key: 'resolution',
      label: 'benchmark.resolution',
      choices: ['1280x720', '1664x936', '1920x1080', '2560x1440', '3440x1440', '5120x1440', '3840x2160'],
    },
    { key: 'profile', label: 'benchmark.profile', choices: ['series-s', 'series-x', 'ps5-pro'] },
    { key: 'upscaler', label: 'benchmark.upscaler', choices: ['off', 'dlss', 'fsr'] },
    {
      key: 'upscalerMode',
      label: 'benchmark.mode',
      choices: ['native', 'ultra quality', 'quality', 'balanced', 'performance', 'ultra performance'],
    },
    {
      key: 'textureDetail',
      label: 'benchmark.textures',
      choices: ['default', 'full', '1 level down', '2 levels down'],
    },
  ]
  const savedFields: [string, MessageId][] = [
    ['resolution', 'benchmark.resolution'],
    ['profile', 'benchmark.profile'],
    ['upscaler', 'benchmark.upscaler'],
    ['upscaler_mode', 'benchmark.mode'],
    ['texture_detail', 'benchmark.textures'],
    ['frame_rate', 'benchmark.cap'],
    ['reflex', 'benchmark.reflex'],
    ['dlss_preset', 'benchmark.dlssPreset'],
    ['hdr', 'benchmark.hdr'],
  ]
  const statusLabels: Record<string, MessageId> = {
    running: 'benchmark.running',
    complete: 'benchmark.complete',
    failed: 'benchmark.failed',
    contaminated: 'benchmark.contaminated',
    cancelled: 'benchmark.cancelled',
    interrupted: 'benchmark.interrupted',
  }

  let track = $state('virage-reference')
  let repeats = $state(1)
  let warmup = $state(false)
  let uncapped = $state(true)
  let note = $state('')
  let variants = $state<BenchmarkVariant[]>([])
  let history = $state<BenchmarkOverview>({ active: false, runs: [] })
  let pending = $state(false)
  let stopping = $state(false)
  let error = $state('')
  let selected = $state<string[]>([])
  let showWarmup = $state(false)
  let detail = $state('')
  const active = $derived(pending || history.active)
  const selectedRuns = $derived(selected.flatMap((id) => history.runs.find((run) => run.id === id) ?? []))
  const first = $derived(selectedRuns[0])
  const latestBatch = $derived(history.runs.find((run) => !run.warmup)?.batch)
  const latest = $derived(history.runs.filter(comparable).filter((run) => run.batch === latestBatch))
  const visible = $derived(history.runs.filter((run) => showWarmup || !run.warmup))
  const opened = $derived(history.runs.find((run) => run.id === detail))
  const number = $derived(new Intl.NumberFormat(LOCALES[i18n.lang], { maximumFractionDigits: 2 }))
  const date = $derived(new Intl.DateTimeFormat(LOCALES[i18n.lang], { dateStyle: 'short', timeStyle: 'short' }))

  async function refresh(): Promise<void> {
    try {
      history = await commands.benchmarkHistory()
      if (!history.active) stopping = false
    } catch (reason) {
      error = messageOf(reason)
    }
  }

  onMount(() => {
    void refresh()
    const timer = setInterval(() => {
      if (active) void refresh()
    }, 2500)
    return () => clearInterval(timer)
  })

  function addVariant(): void {
    variants.push({
      resolution: 'current',
      profile: 'current',
      upscaler: 'current',
      upscalerMode: 'current',
      textureDetail: 'current',
    })
  }

  async function start(): Promise<void> {
    pending = true
    error = ''
    try {
      await commands.startBenchmark($state.snapshot(settings.config), {
        track,
        repeats,
        warmup,
        uncapped,
        note,
        variants: $state.snapshot(variants),
      })
    } catch (reason) {
      error = messageOf(reason)
    } finally {
      pending = false
      await refresh()
    }
  }

  async function stop(): Promise<void> {
    stopping = true
    try {
      await commands.stopBenchmark()
    } catch (reason) {
      stopping = false
      error = messageOf(reason)
    }
  }

  function comparable(run: BenchmarkRun): run is BenchmarkRun & { summary: BenchmarkSummary } {
    return run.status === 'complete' && !run.warmup && !!run.trackHash && run.summary !== null
  }

  function sameTrack(first: BenchmarkRun, run: BenchmarkRun): boolean {
    return first.trackHash === run.trackHash
  }

  function toggle(run: BenchmarkRun): void {
    if (selected.includes(run.id)) selected = selected.filter((id) => id !== run.id)
    else if (selected.length < 4) selected = [...selected, run.id]
  }

  function variantName(index: number): string {
    return index === 0 ? t('benchmark.current') : t('benchmark.variant', { index })
  }

  function mean(values: number[]): number {
    return values.reduce((sum, value) => sum + value, 0) / values.length
  }

  function deviation(values: number[]): number {
    const average = mean(values)
    return Math.sqrt(mean(values.map((value) => (value - average) ** 2)))
  }

  function aggregate(rows: (BenchmarkRun & { summary: BenchmarkSummary })[]) {
    const fps = rows.map((run) => run.summary.fps_mean)
    return {
      count: rows.length,
      fps: mean(fps),
      spread: deviation(fps),
      p95: mean(rows.map((run) => run.summary.frametime_p95_ms)),
      p99: mean(rows.map((run) => run.summary.frametime_p99_ms)),
    }
  }

  const latestGroups = $derived(
    [...new Set(latest.map((run) => run.variant))]
      .sort((a, b) => a - b)
      .map((id) => ({
        id,
        result: aggregate(latest.filter((run) => run.variant === id)),
      })),
  )
</script>

<div class="benchmark">
  <div class="heading">
    <h1>{t('benchmark.title')}</h1>
    <span>VIrage 0.7.2</span>
  </div>
  <section class="panel" aria-labelledby="run-options">
    <h2 id="run-options">{t('benchmark.runOptions')}</h2>
    <div class="options">
      <label>
        {t('benchmark.track')}
        <select bind:value={track} disabled={active}>
          {#each tracks as name (name)}<option value={name}>{name}</option>{/each}
        </select>
      </label>
      <label>
        {t('benchmark.repeats')}
        <select bind:value={repeats} disabled={active}>
          {#each [1, 3, 5] as count (count)}<option value={count}>{count}</option>{/each}
        </select>
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={warmup} disabled={active} />{t('benchmark.warmup')}
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={uncapped} disabled={active} />{t('benchmark.uncapped')}
      </label>
      <label class="note">{t('benchmark.note')}<input bind:value={note} maxlength="500" disabled={active} /></label>
    </div>
    <p>{t('benchmark.fgDisabled')}</p>
    <h3>{t('benchmark.current')}</h3>
    {#each variants as variant, index (variant)}
      <fieldset disabled={active}>
        <legend>{variantName(index + 1)}</legend>
        <div class="options">
          {#each fields as field (field.key)}
            <label>
              {t(field.label)}
              <select
                bind:value={variant[field.key]}
                disabled={field.key === 'upscalerMode' && variant.upscaler === 'off'}
              >
                <option value="current">{t('benchmark.currentValue')}</option>
                {#each field.choices as choice (choice)}<option value={choice}>{choice}</option>{/each}
              </select>
            </label>
          {/each}
          <Button variant="ghost" onclick={() => variants.splice(index, 1)}>{t('benchmark.remove')}</Button>
        </div>
      </fieldset>
    {/each}
    <div class="actions">
      <Button variant="ghost" disabled={active || variants.length >= 3} onclick={addVariant}>
        {t('benchmark.add')}
      </Button>
      {#if active}
        <Button variant="ghost" disabled={stopping} onclick={() => void stop()}>{t('benchmark.stop')}</Button>
        <span role="status">{t(stopping ? 'benchmark.stopping' : 'benchmark.running')}</span>
      {:else}
        <Button variant="primary" disabled={setup.needsSetup} onclick={() => void start()}>
          {t('benchmark.start')}
        </Button>
      {/if}
      {#if setup.needsSetup}<span>{t('benchmark.setup')}</span>{/if}
    </div>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  </section>

  {#if latestGroups.length}
    <section class="panel">
      <h2>{t('benchmark.latest')}</h2>
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>{t('benchmark.configuration')}</th><th>{t('benchmark.repeats')}</th><th>FPS</th><th>p95 (ms)</th><th>
                p99 (ms)
              </th>
            </tr>
          </thead>
          <tbody>
            {#each latestGroups as { id, result } (id)}
              <tr>
                <th scope="row">{variantName(id)}</th><td>{result.count}</td>
                <td>{number.format(result.fps)}{result.count > 1 ? ` ± ${number.format(result.spread)}` : ''}</td>
                <td>{number.format(result.p95)}</td><td>{number.format(result.p99)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
  {/if}

  <section class="panel">
    <div class="heading">
      <h2>{t('benchmark.history')}</h2>
      <label class="check"><input type="checkbox" bind:checked={showWarmup} />{t('benchmark.showWarmup')}</label>
    </div>
    {#if visible.length}
      <p>{t('benchmark.select')}</p>
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>{t('benchmark.compare')}</th><th>{t('benchmark.date')}</th><th>{t('benchmark.track')}</th>
              <th>{t('benchmark.configuration')}</th><th>{t('benchmark.status')}</th><th>FPS</th><th>
                {t('benchmark.details')}
              </th>
            </tr>
          </thead>
          <tbody>
            {#each visible as run (run.id)}
              <tr>
                <td>
                  <input
                    type="checkbox"
                    aria-label={date.format(run.started * 1000) + ' · ' + variantName(run.variant)}
                    checked={selected.includes(run.id)}
                    disabled={!comparable(run) ||
                      (!selected.includes(run.id) &&
                        (selected.length === 4 || (selectedRuns[0] !== undefined && !sameTrack(selectedRuns[0], run))))}
                    onchange={() => toggle(run)}
                  />
                </td>
                <td>{date.format(run.started * 1000)}</td><td>{run.track}</td>
                <td>{variantName(run.variant)} · {run.warmup ? t('benchmark.warmup') : run.repeat}</td>
                <td>{t(statusLabels[run.status] ?? 'benchmark.interrupted')}</td>
                <td>{run.summary ? number.format(run.summary.fps_mean) : '—'}</td>
                <td>
                  <Button variant="ghost" onclick={() => (detail = detail === run.id ? '' : run.id)}>
                    {t('benchmark.details')}
                  </Button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <p>{t('benchmark.empty')}</p>
    {/if}
  </section>

  {#if opened}
    <section class="panel">
      <h2>{t('benchmark.details')} · {opened.track}</h2>
      <p>{opened.adapter ?? t('benchmark.unknownAdapter')} · Mandy {opened.mandy} · VIrage {opened.virage}</p>
      {#if opened.duration !== null}<p>{t('benchmark.duration', { seconds: opened.duration })}</p>{/if}
      {#if opened.note}<p>{opened.note}</p>{/if}
      {#if opened.message}<p class="error">{opened.message}</p>{/if}
      <dl>
        {#each savedFields as [key, label] (key)}
          <dt>{t(label)}</dt>
          <dd>{opened.settings[key] ?? '—'}</dd>
        {/each}
      </dl>
      {#if opened.passes.length}
        <table>
          <thead><tr><th>{t('benchmark.track')}</th><th>FPS</th><th>p95 (ms)</th><th>p99 (ms)</th></tr></thead>
          <tbody>
            {#each opened.passes as pass, index (index)}
              <tr>
                <th scope="row">{pass.name}</th>
                <td>{pass.summary ? number.format(pass.summary.fps_mean) : '—'}</td>
                <td>{pass.summary ? number.format(pass.summary.frametime_p95_ms) : '—'}</td>
                <td>{pass.summary ? number.format(pass.summary.frametime_p99_ms) : '—'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </section>
  {/if}

  {#if first && selectedRuns.length >= 2}
    <section class="panel">
      <h2>{t('benchmark.compare')}</h2>
      {#if selectedRuns.some((run) => !run.adapter || run.adapter !== first.adapter || run.warmed !== first.warmed || run.virage !== first.virage)}
        <p class="error">{t('benchmark.contextDiffers')}</p>
      {/if}
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>{t('benchmark.configuration')}</th>
              {#each selectedRuns as run (run.id)}
                <th>{variantName(run.variant)} · {date.format(run.started * 1000)}</th>
              {/each}
            </tr>
          </thead>
          <tbody>
            {#each [['FPS', 'fps_mean'], ['p95 (ms)', 'frametime_p95_ms'], ['p99 (ms)', 'frametime_p99_ms']] as [label, key] (key)}
              <tr>
                <th scope="row">{label}</th>
                {#each selectedRuns as run (run.id)}
                  {@const value = run.summary?.[key as keyof BenchmarkSummary]}
                  <td>{value === undefined ? '—' : number.format(value)}</td>
                {/each}
              </tr>
            {/each}
            <tr>
              <th scope="row">{t('benchmark.delta')}</th>
              {#each selectedRuns as run, index (run.id)}
                <td>
                  {index === 0 || !first.summary || !run.summary
                    ? '—'
                    : `${number.format((run.summary.fps_mean / first.summary.fps_mean - 1) * 100)} %`}
                </td>
              {/each}
            </tr>
            {#each savedFields.filter( ([key]) => selectedRuns.some((run) => run.settings[key] !== first.settings[key]) ) as [key, label] (key)}
              <tr>
                <th scope="row">{t(label)}</th>{#each selectedRuns as run (run.id)}<td>
                    {run.settings[key] ?? '—'}
                  </td>{/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
  {/if}
</div>

<style>
  .benchmark {
    position: absolute;
    inset: 5rem 4.5% 1.5rem;
    overflow: auto;
    padding: 0 0.4rem 1rem;
  }
  .heading,
  .actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.75rem;
  }
  .heading {
    justify-content: space-between;
  }
  .panel {
    margin-top: 0.8rem;
    padding: 1.1rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 0.75rem;
  }
  h1,
  h2,
  h3 {
    margin: 0 0 0.5rem;
  }
  h3 {
    font-size: 1rem;
  }
  .options {
    display: flex;
    align-items: end;
    flex-wrap: wrap;
    gap: 0.8rem;
  }
  label {
    display: grid;
    gap: 0.35rem;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 0.4rem;
  }
  .note {
    flex: 1 1 12rem;
  }
  select,
  input:not([type='checkbox']) {
    padding: 0.4rem;
    background: var(--bg);
    color: var(--fg);
    border: 1px solid var(--border);
    border-radius: 0.35rem;
  }
  fieldset {
    margin: 0.55rem 0;
    border: 1px solid var(--border);
    border-radius: 0.5rem;
  }
  .actions {
    margin-top: 0.75rem;
  }
  .table-wrap {
    overflow-x: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th,
  td {
    padding: 0.45rem 0.5rem;
    text-align: left;
    border-bottom: 1px solid var(--border-subtle);
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 0.35rem 0.8rem;
  }
  dd {
    margin: 0;
  }
  .error {
    color: var(--danger);
  }
</style>
