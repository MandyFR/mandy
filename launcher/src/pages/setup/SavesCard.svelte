<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import Card from './Card.svelte'
  import SavesPanel from './SavesPanel.svelte'
</script>

<Card title={t('setup.saves.title')}>
  <SavesPanel />
</Card>
