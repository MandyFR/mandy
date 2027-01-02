<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'
  import Switch from '../../lib/ui/Switch.svelte'
  import Card from './Card.svelte'

  const { setup, recommend, report, commands, notices } = useStores()

  let saving = $state(false)

  async function openDiscord(): Promise<void> {
    try {
      await commands.openLink('discord')
    } catch (error) {
      notices.push({ tone: 'error', title: t('setup.help.discord_failed'), body: String(error) })
    }
  }

  async function openCoffee(): Promise<void> {
    try {
      await commands.openLink('coffee')
    } catch (error) {
      notices.push({ tone: 'error', title: t('top.coffee_failed'), body: String(error) })
    }
  }

  async function exportLogs(): Promise<void> {
    saving = true
    try {
      // The store tells the user about the result itself (a notice, for the saved zip and for a failure).
      await setup.saveLogs()
    } catch {
      // Already reported by the store.
    } finally {
      saving = false
    }
  }
</script>

<Card title={t('setup.help.title')}>
  <div class="help">
    <Button variant="ghost" onclick={() => void report.show(null)}>
      {t('setup.help.report')}
      <span aria-hidden="true">→</span>
    </Button>
    <Button variant="ghost" onclick={() => void setup.copyInfo()}>
      {t('setup.help.copy_info')}
      <span aria-hidden="true">⧉</span>
    </Button>
    <Button variant="ghost" disabled={saving} onclick={() => void exportLogs()}>
      {t('setup.help.export_logs')}
      <span aria-hidden="true">↓</span>
    </Button>
    <Button variant="ghost" onclick={() => void openDiscord()}>
      {t('setup.help.discord')}
      <span aria-hidden="true">↗</span>
    </Button>
    <Button variant="ghost" onclick={() => void openCoffee()}>
      Buy Me a Coffee
      <span aria-hidden="true">↗</span>
    </Button>
    <label class="diag">
      {t('setup.help.diagnostic')}
      <Switch
        label={t('setup.help.diagnostic')}
        checked={setup.diagnostic}
        disabled={recommend.busy}
        onchange={(value) => (setup.diagnostic = value)}
      />
    </label>
  </div>
</Card>

<style>
  .help {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }
  /* The buttons of the card are full width, label left and glyph right. */
  .help :global(.btn) {
    width: 100%;
    justify-content: space-between;
    height: 33px;
    font-weight: var(--fw-label);
  }
  /* A ghost button's look around the switch: pressing the words presses the switch. */
  .diag {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    height: 33px;
    padding: 0 6px 0 15px;
    border-radius: var(--r-button);
    box-shadow: inset 0 0 0 1px var(--ui-ghost-line);
    font-size: var(--fs-button);
    font-weight: var(--fw-label);
    letter-spacing: var(--tracking-button);
    cursor: pointer;
  }
  .diag:hover {
    background: var(--ui-hover);
  }
</style>
