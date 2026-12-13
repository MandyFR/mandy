<script lang="ts">
  import type { LaunchOptions, RecommendLine } from '../../lib/backend/types'
  import { t, tId } from '../../lib/i18n/index.svelte'
  import { choiceId } from '../../lib/settings/choices'
  import { LAUNCH_FIELDS } from '../../lib/settings/fields'
  import { useStores } from '../../lib/state/context'
  import { recommendFailureBody } from '../../lib/state/playView'
  import { settingLabel } from '../../lib/state/settingsView'
  import Button from '../../lib/ui/Button.svelte'

  const { recommend, run, notices, profileActive, settings } = useStores()

  /** The launcher's own options a report line can name (`launcher_option`), as LaunchOptions keys. */
  const OPTION_KEYS: Readonly<Record<string, keyof LaunchOptions>> = {
    console: 'console',
    stream_budget: 'streamBudget',
    card_budget: 'cardBudget',
  }

  /** A line's name as the settings pages show it: the launcher option's label, else the game setting's, else its key. */
  function label(line: RecommendLine): string {
    const option = line.launcher_option ? OPTION_KEYS[line.launcher_option] : undefined
    const field = option ? LAUNCH_FIELDS.find((f) => f.key === option) : undefined
    return field ? t(field.label) : settingLabel(line.key, settings.definitions)
  }

  const report = $derived(recommend.report)
  /** Offered once, on a new install the player has not answered yet, when something would change (legacy rule). */
  const shown = $derived(report !== null && report.new_install && report.answer === null && report.changes > 0)
  const lines = $derived((report?.settings ?? []).filter((line) => line.change).slice(0, 6))
  /**
   * A running game writes the settings file back when it quits, and a start reads it: Apply and "Not now" wait while a
   * run is under way (from the moment PLAY is accepted) or another process runs (#3723).
   */
  const running = $derived(run.active || profileActive.current)

  // A failure is an error notice with the backend's message in words (beta's setNotice(error, true)); the store has
  // read the card again by then.
  async function apply(): Promise<void> {
    await recommend.apply()
    if (recommend.error === null) notices.push({ tone: 'info', title: t('play.notice.recommend_applied') })
    else {
      notices.push({
        tone: 'error',
        title: t('play.notice.recommend_apply_failed'),
        body: recommendFailureBody(recommend.error),
      })
    }
  }

  async function decline(): Promise<void> {
    await recommend.decline()
    if (recommend.error === null) notices.push({ tone: 'info', title: t('play.notice.recommend_kept') })
    else {
      notices.push({
        tone: 'error',
        title: t('play.notice.recommend_decline_failed'),
        body: recommendFailureBody(recommend.error),
      })
    }
  }
</script>

{#if shown && report}
  <section class="recommend" data-testid="recommend-card" aria-label={t('play.recommend.title')}>
    <span class="ic" aria-hidden="true">i</span>
    <div class="txt">
      <b>{t('play.recommend.title')}</b>
      <p>{report.hardware.summary}</p>
      <ul>
        {#each lines as line (line.key)}
          <li>
            <span title={line.key}>{label(line)}</span> →
            <strong>{tId(choiceId(line.key, line.proposed), line.proposed)}</strong>
            <span class="why">{line.reason}</span>
          </li>
        {/each}
      </ul>
      <div class="acts">
        <Button variant="ghost" small disabled={recommend.busy || running} onclick={decline}>
          {t('play.recommend.decline')}
        </Button>
        <Button variant="primary" small disabled={recommend.busy || running} onclick={apply}>
          {t('play.recommend.apply')}
        </Button>
      </div>
    </div>
  </section>
{/if}

<style>
  .recommend {
    display: grid;
    grid-template-columns: 28px 1fr;
    gap: 4px 12px;
    align-items: start;
    padding: 14px 16px;
    border-radius: var(--r-notice);
    background: var(--surface-notice);
    backdrop-filter: var(--blur-panel);
    box-shadow: var(--shadow-notice-info);
  }
  .ic {
    width: 24px;
    height: 24px;
    border-radius: var(--r-round);
    display: grid;
    place-items: center;
    font-weight: var(--fw-heavy);
    font-size: 13px;
    margin-top: 1px;
    background: var(--notice-icon-bg-info);
    color: var(--info);
  }
  b {
    display: block;
    font-size: var(--fs-notice-title);
    font-weight: var(--fw-bold);
  }
  p {
    font-size: var(--fs-control);
    color: var(--mute);
  }
  ul {
    list-style: none;
    padding: 0;
    margin: 8px 0 0;
    display: grid;
    gap: 4px;
    font-size: var(--fs-control);
    color: var(--mute);
  }
  li strong {
    color: var(--fg);
    font-weight: var(--fw-label);
  }
  li .why {
    display: block;
    font-size: var(--fs-hint);
    color: var(--sub);
  }
  .acts {
    display: flex;
    gap: 8px;
    margin-top: 10px;
  }
</style>
