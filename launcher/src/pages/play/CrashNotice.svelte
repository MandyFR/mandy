<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { wrongBuild } from '../../lib/state/gameSaid'
  import { crashBody, missingPath, neverOpened } from '../../lib/state/playView'
  import type { RunState } from '../../lib/state/run'
  import Notice from '../../lib/ui/Notice.svelte'

  let {
    run,
    reachedPlaying,
    vendor,
    onconsole,
    onexport,
    onreport,
    sendsReports = true,
    onpaths,
    oncompile,
    onusual,
    onwithout,
    ondismiss,
  }: {
    run: Extract<RunState, { kind: 'failed' }>
    /** The run got as far as playing: only then "after N min of play" is true. */
    reachedPlaying: boolean
    /** The card's maker, for what to try when it was lost. */
    vendor?: number | null
    onconsole: () => void
    onexport: () => void
    /** Opens the report on this crash; not there when there is nothing to report, or it was sent. */
    onreport?: () => void
    /** The report can be sent; else it is saved. */
    sendsReports?: boolean
    /** Opens Settings › Game & Paths, offered when a path the start needs was never chosen, or is another version's. */
    onpaths: () => void
    /** Prepares the shaders without the game, offered when Windows closed a game of the usual engine that waited for them. */
    oncompile: () => void
    /** Goes back to the usual engine, offered after a game of the native one. */
    onusual?: () => void
    /** From now on PLAY starts the game without its mods, offered when it had some. */
    onwithout?: () => void
    ondismiss: () => void
  } = $props()

  /** A game that never opened: the title names what did not start, the game or a Compile only's compile. */
  const refusedTitle = $derived(
    neverOpened(run, reachedPlaying)
      ? run.processKind === 'shaders'
        ? 'play.notice.compile_refused'
        : 'play.notice.start_refused'
      : null,
  )
  const actions = $derived([
    ...(onwithout ? [{ label: t('mods.recovery.without'), onclick: onwithout }] : []),
    ...(run.native && onusual ? [{ label: t('native.off'), onclick: onusual }] : []),
    ...(run.reason === 'not_responding' && !run.native
      ? [{ label: t('play.pre.compile_only'), onclick: oncompile }]
      : []),
    ...(onreport ? [{ label: t(sendsReports ? 'play.notice.send_report' : 'report.save'), onclick: onreport }] : []),
    // Nothing ran, so there is no log to export: the way to the path instead.
    ...(missingPath(run) || wrongBuild(run.said) ? [{ label: t('play.notice.open_paths'), onclick: onpaths }] : []),
    { label: t('play.notice.open_console'), onclick: onconsole },
    ...(missingPath(run) ? [] : [{ label: t('play.notice.export_logs'), onclick: onexport }]),
  ])
</script>

<Notice
  tone="error"
  title={t(refusedTitle ?? (run.native ? 'native.crashed' : 'play.notice.crashed'))}
  body={crashBody(run, reachedPlaying, vendor)}
  {actions}
  {ondismiss}
/>
