<script lang="ts">
  import { tick } from 'svelte'
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import { MAX_REPLY, MAX_SAID, reportText } from '../lib/state/report'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'

  /**
   * A bug report from the player to the team (report.svelte.ts): what they were doing and where to answer them, both if
   * they want, and the very text that leaves, one press away. Only the press of Send sends it.
   */
  const { report, sendsReports } = useStores()

  const OUTCOMES = {
    sent: 'report.sent',
    many: 'report.several',
    failed: 'report.not_sent',
    error: 'report.not_sent',
    development: 'report.development',
  } as const

  const sent = $derived(report.outcome === 'sent')
  /** It did not leave: it can be tried again, or kept as a file. */
  const stuck = $derived(report.outcome !== null && !sent)
  const preview = $derived(report.report ? reportText(report.report, report.said, report.reply) : '')
  const fileName = $derived(report.saved?.split(/[\\/]/).pop() ?? '')

  const close = () => report.close()

  let card: HTMLElement | undefined
  /** A greyed button loses the focus: the one that comes next has it once it is known how it went. */
  async function send(): Promise<void> {
    await report.send()
    await tick()
    card?.querySelector<HTMLElement>('.btn.primary')?.focus()
  }
</script>

<div class="veil" data-testid="report">
  <div class="card" bind:this={card} role="dialog" aria-modal="true" aria-labelledby="report-title" use:modal={close}>
    <h2 id="report-title">
      {t(!report.crash ? 'report.title.manual' : sendsReports ? 'report.title.crash' : 'report.save')}
    </h2>
    {#if !sent}
      <p class="lead">{t(sendsReports ? 'report.lead' : 'report.lead_file')}</p>

      <label class="line" for="report-said">
        {t('report.said')}
        <span class="opt">{t('report.optional')}</span>
      </label>
      <textarea
        id="report-said"
        rows="3"
        maxlength={MAX_SAID}
        placeholder={t('report.said.example')}
        disabled={report.sending}
        bind:value={report.said}></textarea>

      <label class="line" for="report-reply">
        {t('report.reply')}
        <span class="opt">{t('report.optional')}</span>
      </label>
      <input
        id="report-reply"
        type="text"
        maxlength={MAX_REPLY}
        autocomplete="off"
        spellcheck="false"
        disabled={report.sending}
        bind:value={report.reply}
      />

      <details>
        <summary>{t(sendsReports ? 'report.preview' : 'report.preview_file')}</summary>
        {#if report.report}
          <!-- A long log scrolls, by the keyboard too. -->
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <pre tabindex="0" role="region" aria-label={t('report.preview')}>{preview}</pre>
        {/if}
      </details>
    {/if}

    <!-- Always there, so that a screen reader says what comes in it. -->
    <div class="said" role="status">
      {#if report.sending}
        <p>{t('report.sending')}</p>
      {:else if sent}
        <p class="good">{t('report.sent', { number: report.number ?? 1 })}</p>
      {:else if report.outcome}
        <p class="bad">{t(OUTCOMES[report.outcome])}</p>
      {:else if !report.report && !report.error}
        <p>{t('report.preparing')}</p>
      {/if}
      {#if report.saved}
        <p>{t('report.saved', { file: fileName })}</p>
      {:else if report.error}
        <p class="bad">{t(report.report ? 'report.save_failed' : 'report.prepare_failed', { why: report.error })}</p>
      {/if}
    </div>

    <div class="acts">
      {#if sent}
        <Button variant="primary" onclick={close}>{t('report.close')}</Button>
      {:else if !sendsReports}
        <Button variant="ghost" onclick={close}>{t(report.saved ? 'report.close' : 'report.cancel')}</Button>
        <Button variant="primary" disabled={!report.report} onclick={() => void report.save()}>
          {t('report.save')}
        </Button>
      {:else}
        <Button variant="ghost" disabled={report.sending} onclick={close}>{t('report.cancel')}</Button>
        {#if stuck}
          <Button variant="ghost" disabled={report.sending} onclick={() => void report.save()}>
            {t('report.save')}
          </Button>
        {/if}
        <Button variant="primary" disabled={report.sending || !report.report} onclick={() => void send()}>
          {t(stuck ? 'report.again' : 'report.send')}
        </Button>
      {/if}
    </div>
  </div>
</div>

<style>
  .veil {
    position: absolute;
    inset: 0;
    z-index: 10;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 0.55);
  }
  .card {
    width: var(--report-w);
    max-height: calc(100% - 40px);
    overflow: auto;
    padding: 24px 28px;
    border-radius: var(--r-update);
    background: var(--surface-profile-on);
    box-shadow: var(--shadow-update);
    animation: card-in var(--dur-update-move) var(--ease-out) both;
    overflow-wrap: anywhere;
  }
  h2 {
    font-size: var(--fs-drawer-title);
    line-height: 1.15;
  }
  .lead {
    margin-top: 6px;
    font-size: var(--fs-control);
    color: var(--mute);
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
    margin: 16px 0 6px;
    font-size: var(--fs-row);
    font-weight: var(--fw-label);
  }
  .opt {
    font-size: var(--fs-small);
    font-weight: var(--fw-body);
    color: var(--sub);
  }
  textarea,
  input {
    display: block;
    width: 100%;
    padding: 8px 11px;
    border: 0;
    border-radius: var(--r-control);
    background: var(--ui-field);
    box-shadow: inset 0 0 0 1px var(--line);
    color: var(--fg);
    font: inherit;
    font-size: var(--fs-text-field);
  }
  textarea {
    resize: none;
    line-height: 1.45;
  }
  textarea:hover,
  input:hover {
    background: var(--ui-field-hover);
  }
  ::placeholder {
    color: var(--sub);
    opacity: 1;
  }
  details {
    margin-top: 16px;
  }
  summary {
    width: fit-content;
    font-size: var(--fs-control);
    color: var(--mute);
    cursor: pointer;
  }
  summary:hover {
    color: var(--fg);
  }
  pre {
    max-height: 190px;
    overflow: auto;
    margin-top: 8px;
    padding: 10px 12px;
    border-radius: var(--r-control);
    background: var(--ui-field);
    font-family: var(--font-mono);
    font-size: var(--fs-small);
    line-height: 1.5;
    white-space: pre-wrap;
    user-select: text;
  }
  .said p {
    margin-top: 14px;
    font-size: var(--fs-control);
    color: var(--mute);
  }
  .said .good {
    color: var(--ok);
  }
  .said .bad {
    color: var(--bad);
  }
  .acts {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 18px;
  }
  @keyframes card-in {
    from {
      opacity: 0;
      transform: translateY(-6px) scale(0.98);
    }
  }
</style>
