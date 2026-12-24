<script lang="ts">
  import NoticeView from '../lib/ui/Notice.svelte'
  import { useStores } from '../lib/state/context'

  const { notices } = useStores()

  /**
   * Being read, a notice stays: the pointer over it or the focus inside it holds an information notice's time out, and
   * it gets a fresh 6 s once both have left (`NoticeStore.hold` / `release`; other notices wait for the player anyway).
   */
  function holdWhileRead(node: HTMLElement, id: string): { destroy(): void } {
    // The newest is the last: seen even where the column scrolls.
    node.scrollIntoView?.({ block: 'nearest' })
    const enter = (): void => notices.hold(id, 'pointer')
    const leave = (): void => notices.release(id, 'pointer')
    const focusIn = (): void => notices.hold(id, 'focus')
    const focusOut = (event: FocusEvent): void => {
      // A move of the focus inside the notice (to its other button) is not a leave.
      const to = event.relatedTarget
      if (!(to instanceof Node && node.contains(to))) notices.release(id, 'focus')
    }
    node.addEventListener('pointerenter', enter)
    node.addEventListener('pointerleave', leave)
    node.addEventListener('focusin', focusIn)
    node.addEventListener('focusout', focusOut)
    return {
      destroy() {
        node.removeEventListener('pointerenter', enter)
        node.removeEventListener('pointerleave', leave)
        node.removeEventListener('focusin', focusIn)
        node.removeEventListener('focusout', focusOut)
      },
    }
  }
</script>

<!--
  One column at the top right. The page's own cards (a crash, recommended settings) are moved into the first slot, so the
  notices the stores raise stack below them and never cover them.
-->
<div class="host" data-testid="notice-host">
  <div class="page-slot" data-notice-slot></div>
  {#each notices.items as notice (notice.id)}
    <div data-notice={notice.id} use:holdWhileRead={notice.id}>
      <NoticeView
        tone={notice.tone}
        title={notice.title}
        body={notice.body}
        actions={notice.actions}
        ondismiss={() => notices.dismiss(notice.id)}
      />
    </div>
  {/each}
</div>

<style>
  .host {
    position: absolute;
    right: var(--page-margin);
    top: var(--notice-top);
    width: var(--notice-w);
    z-index: 8;
    display: flex;
    flex-direction: column;
    gap: 10px;
    pointer-events: none;
  }
  /*
   * PC SETUP's head has its buttons where the column starts (Check again, Fix all): there the column lies over the side
   * column instead (This PC first), under the head and beside the checks, so a notice covers no button of the head
   * and none of a check row.
   */
  :global(.win[data-page='setup']) .host {
    top: var(--page-content-top);
    width: var(--side-w);
    /*
     * The column is narrow, so a long warning or two stacked ones run tall: it ends with the side column and scrolls
     * inside. The column takes the pointer there, so its scroll bar can be taken.
     */
    max-height: var(--setup-notice-max-h);
    overflow-y: auto;
    overscroll-behavior: contain;
    pointer-events: auto;
  }
  :global(.win[data-page='setup']) .host::-webkit-scrollbar {
    width: 8px;
  }
  :global(.win[data-page='setup']) .host::-webkit-scrollbar-thumb {
    background: var(--ui-scroll-thumb);
    border-radius: var(--r-bar);
  }
  /*
   * CONSOLE's head has its buttons there too (Copy, Clear, Open logs folder), and the filters' row is under them: there
   * the column starts at the log's own top, so a notice covers log lines only. SETTINGS keeps the top right: its notices
   * are errors from the row being edited.
   */
  :global(.win[data-page='console']) .host {
    top: var(--console-log-top);
  }
  .host > :global(*) {
    pointer-events: auto;
  }
  /* The slot has no box of its own: what a page puts in it is a row of the column (an empty one takes no gap). */
  .page-slot {
    display: contents;
  }
</style>
