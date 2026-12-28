<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { useStores } from '../../lib/state/context'
  import { pictureSteps, type Size } from '../../lib/state/pictureSteps'

  /** The way of the picture on a Mac: what the game computes, what MetalFX makes of it, and what covers the screen. */
  const { settings, displays } = useStores()

  $effect(() => void displays.refresh())

  const steps = $derived(pictureSteps(settings.config.launch, settings.values, displays.current))
  const same = (a: Size, b: Size | null): boolean => b !== null && a[0] === b[0] && a[1] === b[1]
  const text = (size: Size): string => `${size[0]} × ${size[1]}`
  /** A box as a part of the screen's, in percent. */
  const box = (size: Size, whole: Size): string =>
    `width: ${(100 * size[0]) / whole[0]}%; height: ${(100 * size[1]) / whole[1]}%`

  const rows = $derived.by(() => {
    if (!steps) return []
    const { game, made, screen } = steps
    return [
      { id: 'game', size: game, what: t('settings.picture.game') },
      ...(same(game, made) ? [] : [{ id: 'made', size: made, what: t('settings.picture.metalfx') }]),
      ...(screen && !same(made, screen) ? [{ id: 'screen', size: screen, what: t('settings.picture.screen') }] : []),
    ]
  })
</script>

{#if steps}
  <section class="card" aria-labelledby="picture-title" data-testid="picture-card">
    <h3 id="picture-title">{t('settings.picture.title')}</h3>
    {#if steps.whole}
      {@const whole = steps.whole}
      <div class="drawing" style:aspect-ratio="{whole[0]} / {whole[1]}" aria-hidden="true">
        {#each [...rows].reverse() as { id, size } (id)}<i class={id} style={box(size, whole)}></i>{/each}
      </div>
    {/if}
    <ul class="tnum">
      {#each rows as { id, size, what } (id)}
        <li><i class={id} aria-hidden="true"></i><b>{text(size)}</b><span>{what}</span></li>
      {/each}
    </ul>
    {#if steps.fps}
      <p class="tnum">
        <b>{t('settings.picture.fps', { fps: String(steps.fps.shown) })}</b>
        {#if steps.fps.shown > steps.fps.game}
          {t('settings.picture.fps.generated', {
            game: String(steps.fps.game),
            more: String(steps.fps.shown - steps.fps.game),
          })}
        {/if}
      </p>
    {/if}
  </section>
{/if}

<style>
  .card {
    padding: 13px 16px 14px;
    border-radius: var(--r-panel);
    background: var(--surface-profile);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  h3 {
    font-size: var(--fs-button);
    font-weight: var(--fw-bold);
  }
  .drawing {
    position: relative;
    margin: 10px 0 12px;
    max-height: 120px;
    max-width: 100%;
    border-radius: 6px;
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .drawing i {
    position: absolute;
    left: 0;
    bottom: 0;
    border-radius: 5px;
    box-shadow: inset 0 0 0 1px currentColor;
    background: color-mix(in srgb, currentColor 14%, transparent);
  }
  .game {
    color: var(--native-a);
  }
  .made {
    color: var(--native-b);
  }
  .screen {
    color: var(--mute);
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 6px;
  }
  li {
    display: grid;
    grid-template-columns: 10px auto;
    column-gap: 9px;
    align-items: center;
    font-size: var(--fs-control);
  }
  li i {
    width: 10px;
    height: 10px;
    border-radius: 3px;
    background: currentColor;
  }
  li span {
    grid-column: 2;
    font-size: var(--fs-hint);
    color: var(--sub);
  }
  b {
    font-weight: var(--fw-label);
    color: var(--fg);
  }
  p {
    margin: 12px 0 0;
    padding-top: 10px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-hint);
    color: var(--sub);
  }
  p b {
    display: block;
    font-size: var(--fs-control);
  }
</style>
