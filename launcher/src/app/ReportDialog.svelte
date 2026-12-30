<script lang="ts">
  import { tick } from 'svelte'
  import { formatAgo } from '../lib/i18n/format'
  import { t } from '../lib/i18n/index.svelte'
  import { useStores } from '../lib/state/context'
  import type { MyReport } from '../lib/backend/types'
  import { canWriteBack, MAX_SAID, pieces, reportText } from '../lib/state/report'
  import Button from '../lib/ui/Button.svelte'
  import { modal } from '../lib/ui/modal'
  import Segmented from '../lib/ui/Segmented.svelte'
  import { versionName } from '../lib/version'

  /**
   * A bug report from the player to the team (report.svelte.ts): what they were doing, if they want, and the very text
   * that leaves, one press away. Only the press of Send sends it. Beside it, the reports they sent already, with where the
   * team is with each and its answer.
   */
  const { report, sendsReports } = useStores()

  const OUTCOMES = {
    sent: 'report.sent',
    many: 'report.several',
    failed: 'report.not_sent',
    error: 'report.not_sent',
    development: 'report.development',
  } as const

  const STATES = {
    looking: 'report.state.looking',
    dev: 'report.state.dev',
    fixed: 'report.state.fixed',
    answered: 'report.state.answered',
  } as const

  const sent = $derived(report.outcome === 'sent')
  /** Those sent already are beside a new one made by hand; after a crash, the window is about that crash until it left. */
  const both = $derived((!report.crash || sent) && report.mine.length > 0)
  const mine = $derived(both && report.view === 'mine')
  /** It did not leave: it can be tried again, or kept as a file. */
  const stuck = $derived(report.outcome !== null && !sent)
  const preview = $derived(report.report ? reportText(report.report, report.said) : '')
  const fileName = $derived(report.saved?.split(/[\\/]/).pop() ?? '')

  /** The report whose answer the player writes back to, their words, and how the last press of Send went. */
  let answering = $state<number | null>(null)
  let words = $state('')
  let writing = $state(false)
  let wentWrong = $state<keyof typeof BACKS | null>(null)
  const BACKS = {
    many: 'report.several',
    late: 'report.back.late',
    failed: 'report.not_sent',
    error: 'report.not_sent',
    development: 'report.development',
  } as const

  async function answer(one: MyReport): Promise<void> {
    if (answering !== one.number) words = ''
    answering = one.number
    wentWrong = null
    await tick()
    card?.querySelector<HTMLElement>('#report-back')?.focus()
  }

  async function writeBack(one: MyReport): Promise<void> {
    writing = true
    const went = await report.writeBack(one, words)
    writing = false
    wentWrong = went === 'sent' ? null : went
    if (went === 'sent' || went === 'late') {
      answering = null
      words = ''
    }
    await tick()
    card?.querySelector<HTMLElement>(answering === null ? '.btn.primary' : '#report-back')?.focus()
  }

  const close = () => {
    if (!writing) report.close()
  }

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
    {#if both}
      <div class="views">
        <Segmented
          label={t('report.views')}
          options={[
            { value: 'new', label: t('report.view.new') },
            { value: 'mine', label: t('report.view.mine') },
          ]}
          value={report.view}
          onchange={(view) => report.turnTo(view)}
        />
      </div>
    {/if}
    {#if mine}
      <!-- A long list scrolls, by the keyboard too. -->
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <ul class="mine" tabindex="0" aria-label={t('report.view.mine')}>
        {#each report.mine as one (one.number)}
          <li>
            <div class="head">
              <span class="which">
                <b>{t('report.number', { number: one.number })}</b>
                <span class="ago">{formatAgo(one.sentAt)}</span>
              </span>
              <span class="state {one.state}">
                {one.state === 'fixed' && one.version
                  ? t('report.state.fixed_in', { version: versionName(one.version) })
                  : t(STATES[one.state])}
              </span>
            </div>
            <p class="about">{one.about || t(one.crash ? 'report.about.crash' : 'report.about.none')}</p>
            {#if one.answer}
              <p class="answer" class:news={one.news}>
                {#each pieces(one.answer) as piece, i (i)}
                  {#if piece.kind === 'bold'}<b>{piece.text}</b>{:else if piece.kind === 'code'}<code>
                      {piece.text}
                    </code>{:else}{piece.text}{/if}
                {/each}
              </p>
              {#if one.back}
                <p class="back"><b>{t('report.back.you')}</b> {one.back}</p>
              {:else if canWriteBack(one) && answering === one.number}
                <label class="line" for="report-back">{t('report.back.words')}</label>
                <textarea id="report-back" rows="3" maxlength={MAX_SAID} disabled={writing} bind:value={words}
                ></textarea>
                <p class="where">{t('report.back.where')}</p>
                <div class="write">
                  <Button variant="ghost" small disabled={writing || !words.trim()} onclick={() => writeBack(one)}>
                    {t(writing ? 'report.sending' : 'report.send')}
                  </Button>
                </div>
              {:else if canWriteBack(one)}
                <div class="write">
                  <Button variant="ghost" small disabled={writing} onclick={() => answer(one)}>
                    {t('report.back')}
                  </Button>
                </div>
              {/if}
            {/if}
          </li>
        {/each}
      </ul>
    {:else if !sent}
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
      {#if mine}
        {#if wentWrong}<p class="bad">{t(BACKS[wentWrong])}</p>{/if}
      {:else if report.sending}
        <p>{t('report.sending')}</p>
      {:else if sent}
        <p class="good">{t('report.sent', { number: report.number ?? 1 })}</p>
        <p>{t('report.sent.follow')}</p>
      {:else if report.outcome}
        <p class="bad">{t(OUTCOMES[report.outcome])}</p>
      {:else if !report.report && !report.error}
        <p>{t('report.preparing')}</p>
      {/if}
      {#if report.saved && !mine}
        <p>{t('report.saved', { file: fileName })}</p>
      {:else if report.error && !mine}
        <p class="bad">{t(report.report ? 'report.save_failed' : 'report.prepare_failed', { why: report.error })}</p>
      {/if}
    </div>

    <div class="acts">
      {#if sent || mine}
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
  textarea {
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
  textarea:hover {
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
  .views {
    margin-top: 14px;
  }
  /* The bar it scrolls by stands in the card's margin, not over the words. */
  .mine {
    max-height: 340px;
    overflow: auto;
    margin: 14px -16px 0 0;
    padding: 0 16px 0 0;
    list-style: none;
  }
  .mine li + li {
    margin-top: 14px;
    padding-top: 14px;
    border-top: 1px solid var(--line);
  }
  .head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    font-size: var(--fs-control);
  }
  .ago {
    margin-left: 8px;
    font-size: var(--fs-small);
    color: var(--sub);
  }
  .state {
    flex: none;
    font-size: var(--fs-small);
    font-weight: var(--fw-label);
    color: var(--mute);
  }
  .state.dev {
    color: var(--warn);
  }
  .state.fixed,
  .state.answered {
    color: var(--ok);
  }
  .about {
    margin-top: 4px;
    font-size: var(--fs-control);
    color: var(--mute);
  }
  .answer {
    margin-top: 8px;
    padding: 10px 12px;
    border-radius: var(--r-control);
    background: var(--ui-field);
    font-size: var(--fs-control);
    line-height: 1.5;
    white-space: pre-wrap;
    user-select: text;
  }
  .back {
    margin-top: 8px;
    font-size: var(--fs-control);
    color: var(--mute);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .where {
    margin-top: 6px;
    font-size: var(--fs-small);
    color: var(--sub);
  }
  .write {
    margin-top: 8px;
  }
  .answer.news {
    box-shadow: inset 2px 0 0 var(--accent);
  }
  code {
    font-family: var(--font-mono);
    font-size: var(--fs-small);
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
