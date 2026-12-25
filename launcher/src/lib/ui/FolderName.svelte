<script lang="ts">
  import { folderParts } from '../state/savesView'

  /** The data folder of a saves folder on one line. Its end tells one program from another, so its start gives way. */
  let { saves }: { saves: string } = $props()

  const parts = $derived(folderParts(saves))
</script>

<span class="path"><span class="start">{parts[0]}</span><span class="end">{parts[1]}</span></span>

<style>
  .path {
    display: flex;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
  }
  .start,
  .end {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .start {
    flex: 0 1 auto;
  }
  /* Cut only where the line has no room for it alone. */
  .end {
    flex: 0 0.0001 auto;
  }
</style>
