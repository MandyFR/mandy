<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { crashBody, missingPath } from '../../lib/state/playView'
  import type { RunState } from '../../lib/state/run'
  import Notice from '../../lib/ui/Notice.svelte'

  let {
    run,
    reachedPlaying,
    onconsole,
    onexport,
    onreport,
    onpaths,
    ondismiss,
  }: {
    run: Extract<RunState, { kind: 'failed' }>
    /** The run got as far as playing: only then "after N min of play" is true. */
    reachedPlaying: boolean
    onconsole: () => void
    onexport: () => void
    /** Opens the report on this crash; not there when there is nothing to report, or it was sent. */
    onreport?: () => void
    /** Opens Settings › Game & Paths, offered when a path the start needs was never chosen. */
    onpaths: () => void
    ondismiss: () => void
  } = $props()

  /** A refused start names what did not start: the game, or a Compile only's compile. */
  const refusedTitle = $derived(
    run.refused ? (run.processKind === 'shaders' ? 'play.notice.compile_refused' : 'play.notice.start_refused') : null,
  )
  const actions = $derived([
    ...(onreport ? [{ label: t('play.notice.send_report'), onclick: onreport }] : []),
    // Nothing ran, so there is no log to export: the way to the path instead.
    ...(missingPath(run) ? [{ label: t('play.notice.open_paths'), onclick: onpaths }] : []),
    { label: t('play.notice.open_console'), onclick: onconsole },
    ...(missingPath(run) ? [] : [{ label: t('play.notice.export_logs'), onclick: onexport }]),
  ])
</script>

<Notice
  tone="error"
  title={t(refusedTitle ?? 'play.notice.crashed')}
  body={crashBody(run, reachedPlaying)}
  {actions}
  {ondismiss}
/>
