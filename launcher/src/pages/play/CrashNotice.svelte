<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { crashBody } from '../../lib/state/playView'
  import type { RunState } from '../../lib/state/run'
  import Notice from '../../lib/ui/Notice.svelte'

  let {
    run,
    reachedPlaying,
    onconsole,
    onexport,
    ondismiss,
  }: {
    run: Extract<RunState, { kind: 'failed' }>
    /** The run got as far as playing: only then "after N min of play" is true. */
    reachedPlaying: boolean
    onconsole: () => void
    onexport: () => void
    ondismiss: () => void
  } = $props()

  /** A refused start names what did not start: the game, or a Compile only's compile. */
  const refusedTitle = $derived(
    run.refused ? (run.processKind === 'shaders' ? 'play.notice.compile_refused' : 'play.notice.start_refused') : null,
  )
</script>

<Notice
  tone="error"
  title={t(refusedTitle ?? 'play.notice.crashed')}
  body={crashBody(run, reachedPlaying)}
  actions={[
    { label: t('play.notice.open_console'), onclick: onconsole },
    { label: t('play.notice.export_logs'), onclick: onexport },
  ]}
  {ondismiss}
/>
