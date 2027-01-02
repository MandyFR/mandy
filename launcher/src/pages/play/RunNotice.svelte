<script lang="ts">
  import { useNavigate, useStores } from '../../lib/state/context'
  import CrashNotice from './CrashNotice.svelte'

  /** Why the last run failed, on the page the player is on: PLAY starts from every page. */
  let { ondismissed }: { ondismissed?: () => void } = $props()

  const { run, setup, report, sendsReports, hardware, engine, settings } = useStores()
  const navigate = useNavigate()

  const failed = $derived(run.state.kind === 'failed' ? run.state : null)

  async function exportLogs(): Promise<void> {
    try {
      // The store says where the zip went (or why it did not): the notice adds nothing.
      await setup.saveLogs()
    } catch {
      // The store raised an error notice already.
    }
  }
</script>

{#if failed}
  <CrashNotice
    run={failed}
    reachedPlaying={run.reachedPlaying}
    vendor={hardware.current?.vendor}
    onconsole={() => navigate('console')}
    onexport={exportLogs}
    onreport={failed.reportable && !report.sentFor(failed) ? () => void report.show(failed) : undefined}
    {sendsReports}
    onpaths={() => navigate('settings', 'paths')}
    oncompile={() => void run.prepare()}
    onwithout={(failed.mods?.length || failed.modAtFault) && !settings.config.launch.withoutMods
      ? () => settings.setLaunch('withoutMods', true)
      : undefined}
    onusual={engine.native && engine.offered ? () => engine.choose('usual') : undefined}
    ondismiss={() => {
      run.dismiss()
      ondismissed?.()
    }}
  />
{/if}
