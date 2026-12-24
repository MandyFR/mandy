<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import Button from '../../lib/ui/Button.svelte'

  /** SETTINGS › Launcher › Updates: a Mandy zip from a file, for the day the sites do not answer. */
  const { givenZip } = useStores()
</script>

<Button variant="ghost" small onclick={() => void givenZip.pick()}>{t('settings.launcher.givenZip.button')}</Button>
