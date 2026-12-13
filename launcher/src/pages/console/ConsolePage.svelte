<script lang="ts">
  import { t, tn } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import PageTitle from '../PageTitle.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import Filters from './Filters.svelte'
  import LogView from './LogView.svelte'
  import { messageOf } from '../../lib/util'

  /** "Copied" stays on the button this long. */
  const COPIED_MS = 1400

  const { console: log, setup, notices, motion } = useStores()

  let copied = $state(false)
  let copiedTimer: ReturnType<typeof setTimeout> | null = null

  async function copy(): Promise<void> {
    try {
      await log.copyVisible()
    } catch (error) {
      notices.push({ tone: 'error', title: t('console.copy_failed'), body: messageOf(error) })
      return
    }
    copied = true
    if (copiedTimer) clearTimeout(copiedTimer)
    copiedTimer = setTimeout(() => {
      copiedTimer = null
      copied = false
    }, COPIED_MS)
  }

  async function openLogs(): Promise<void> {
    try {
      await setup.openLogs()
    } catch (error) {
      notices.push({ tone: 'error', title: t('setup.notice.open_logs_failed'), body: messageOf(error) })
    }
  }

  $effect(() => () => {
    if (copiedTimer) clearTimeout(copiedTimer)
  })
</script>

<section class="console">
  <div class="head">
    <div class="txt">
      <PageTitle text={t('console.title')} animate={motion.animate} />
      <p class="sum">{tn('console.summary', log.lines.length)}</p>
    </div>
    <div class="act">
      <Button variant="ghost" onclick={copy}>{copied ? t('console.copied') : t('console.copy')}</Button>
      <Button variant="ghost" onclick={() => log.clear()}>{t('console.clear')}</Button>
      <Button variant="ghost" onclick={openLogs}>{t('console.open_logs')}</Button>
    </div>
  </div>

  <div class="tool">
    <Filters filter={log.filter} counts={log.counts} onselect={(f) => (log.filter = f)} />
    <span class="sp"></span>
    <label class="follow">
      {t('console.follow')}
      <Switch label={t('console.follow')} checked={log.follow} onchange={(v) => (log.follow = v)} />
    </label>
  </div>

  <LogView lines={log.visible} follow={log.follow} animate={motion.animate} filter={log.filter} />
</section>

<style>
  .console {
    position: absolute;
    inset: 0;
  }
  .head {
    position: absolute;
    left: var(--page-margin);
    right: var(--page-margin);
    top: var(--page-head-top);
    display: flex;
    align-items: flex-end;
    gap: 20px;
  }
  .txt {
    flex: 1;
    min-width: 0;
  }
  .sum {
    color: var(--mute);
    margin-top: 9px;
    font-size: var(--fs-row);
    font-variant-numeric: tabular-nums;
  }
  .act {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .tool {
    position: absolute;
    left: var(--page-margin);
    right: var(--page-margin);
    top: var(--console-toolbar-top);
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .sp {
    flex: 1;
  }
  .follow {
    display: inline-flex;
    align-items: center;
    gap: 9px;
    font-size: var(--fs-control);
    color: var(--mute);
    margin-right: 6px;
    cursor: pointer;
  }
</style>
