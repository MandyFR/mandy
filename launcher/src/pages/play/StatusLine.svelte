<script lang="ts">
  import { t, tn } from '../../lib/i18n/index.svelte'
  import Lnk from './Lnk.svelte'
  import type { PlayScreen } from '../../lib/state/playScreen'
  import type { RunState } from '../../lib/state/run'
  import { compileSteps, stepProgress } from '../../lib/state/playView'
  import type { PrepareState } from '../../lib/backend/types'
  import { onMac } from '../../lib/util'

  let {
    screen,
    run,
    prepare,
    problems,
    waiting = false,
    native = false,
    oncompile,
    onsetup,
  }: {
    screen: PlayScreen
    run: RunState
    prepare: PrepareState
    /** The titles of the PC SETUP rows to fix (the badge's rows), in page order. */
    problems: string[]
    /** Runtime packages are installing: "Compile only" waits, as PLAY does. */
    waiting?: boolean
    /** PLAY starts the native engine, which prepares its own on its way: only a Mac's launcher has it compile without the game. */
    native?: boolean
    /** "Compile only". */
    oncompile: () => void
    /** The link to PC SETUP. */
    onsetup: () => void
  } = $props()

  const compiling = $derived(screen === 'compiling-shaders' || screen === 'compiling-pipelines')
  const steps = $derived(compileSteps(prepare))
  const at = $derived(stepProgress(run, steps)?.step ?? 0)
  /** The steps shown: both, or the pipelines alone when the shaders are kept. */
  const list = $derived(
    steps === 2
      ? ([
          { id: 'shaders', label: t('play.steps.shaders') },
          { id: 'pipelines', label: t('play.steps.pipelines') },
        ] as const)
      : ([{ id: 'pipelines', label: t('play.steps.pipelines') }] as const),
  )
  const reason = $derived(
    screen === 'first-start'
      ? t(!native ? 'play.pre.not_compiled' : onMac() ? 'play.pre.mac_first' : 'play.pre.native_first')
      : screen === 'new-driver'
        ? t('play.pre.new_driver')
        : screen === 'may-compile'
          ? t('play.pre.may_compile')
          : null,
  )
  /** The launcher cannot tell whether PLAY compiles first: the reason is neutral (a grey dot, not the pink one). */
  const neutral = $derived(screen === 'may-compile')
  /**
   * PC SETUP's problems, where PLAY is offered as is (ready, update ready, after a failure): which one, or how many when
   * the line has no room for their names (they are in the title). The first-start, new-driver and may-compile screens keep
   * their reason, which says what PLAY may do first.
   */
  const issue = $derived(
    (screen === 'ready' || screen === 'update-ready' || screen === 'failed') && problems.length > 0
      ? tn('play.pre.to_fix', problems.length, { names: problems.join(', ') })
      : null,
  )
</script>

{#if compiling}
  <div class="pre" data-testid="status-line">
    <ol class="steps" aria-label={t('play.steps.label')}>
      {#each list as step, i (step.id)}
        <li class:on={i === at} class:done={i < at} aria-current={i === at ? 'step' : undefined}>
          <i aria-hidden="true">{i < at ? '✓' : i + 1}</i>{step.label}
        </li>
      {/each}
    </ol>
  </div>
{:else if reason}
  <div class="pre" data-testid="status-line">
    <span class="st" class:neutral>{reason}</span>
    {#if !native || onMac()}<Lnk onclick={oncompile} disabled={waiting}>{t('play.pre.compile_only')}</Lnk>{/if}
  </div>
{:else if issue}
  <div class="pre" data-testid="status-line">
    <!-- A long name is cut at the edge of the line; the whole of it stays in the title. -->
    <span class="st issue"><span class="txt" title={problems.join(', ')}>{issue}</span></span>
    <Lnk onclick={onsetup}>{t('nav.setup')}</Lnk>
  </div>
{/if}

<style>
  .pre {
    min-height: 18px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
    font-size: var(--fs-hint);
    color: var(--mute);
  }
  .st {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }
  .st::before {
    content: '';
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: var(--r-round);
    background: var(--accent);
  }
  .st.neutral::before {
    background: var(--mute);
  }
  .issue {
    min-width: 0;
  }
  .txt {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .steps {
    display: flex;
    gap: 14px;
    list-style: none;
    padding: 0;
    font-size: var(--fs-steps);
    font-weight: var(--fw-label);
    letter-spacing: var(--tracking-steps);
    text-transform: uppercase;
    color: var(--sub);
  }
  li {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    transition: color var(--dur-steps) ease;
  }
  li i {
    font-style: normal;
    width: 18px;
    height: 18px;
    border-radius: var(--r-round);
    display: grid;
    place-items: center;
    font-size: var(--fs-tiny);
    box-shadow: inset 0 0 0 1px var(--step-ring);
  }
  li.on {
    color: var(--fg);
  }
  li.on i {
    background: var(--cream);
    color: var(--ink);
    box-shadow: none;
  }
  li.done i {
    background: var(--ok-bg);
    color: var(--ok);
    box-shadow: none;
  }
</style>
