<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { PROFILE_IDS, profileSettings, type ProfileId } from '../../lib/settings/profiles'
  import { settingValue } from '../../lib/settings/rules'
  import { useStores } from '../../lib/state/context'
  import { recommendedProfile } from '../../lib/state/recommended'
  import { PROFILE_LABEL, modeLabel, presetLabel, upscalerName } from '../../lib/state/upscalingLabel'
  import { fit } from '../../lib/ui/fit'
  import { useTouch } from './saveContext'

  /**
   * The four profiles, and the player's own settings beside them. A profile sets the graphics preset, the upscaler and
   * its mode, and the texture detail this card's memory takes: all of it is written on its card, and nothing else
   * changes. The player's own are kept apart, and one press puts them back.
   */
  const { settings, hardware } = useStores()
  const touch = useTouch()

  const active = $derived(settings.profile(hardware.current))
  const advised = $derived(recommendedProfile(hardware.current))

  const cards = $derived(
    PROFILE_IDS.map((id) => {
      const { preset, upscaler, mode, texture } = profileSettings(id, hardware.current, settings.definitions)
      const now = settingValue(settings.values, 'upscaler')
      const name = upscalerName(upscaler ?? (now === 'off' ? 'default' : now), hardware.current)
      return {
        id,
        name: t(PROFILE_LABEL[id]),
        preset: presetLabel(preset),
        mode: modeLabel(name, mode),
        // Said only when it takes something away: "textures −1", a level as the row counts them.
        texture:
          texture && texture !== 'default'
            ? t('settings.profile.textures', { level: `−${Number.parseInt(texture, 10)}` })
            : null,
      }
    }),
  )

  /** Nothing of the player's own was replaced, and a profile is on: there is nothing to go back to. */
  const nothingKept = $derived(active !== null && !settings.hasOwnSettings)

  function choose(id: ProfileId): void {
    settings.applyProfile(id, hardware.current)
    touch()
  }

  function own(): void {
    if (active === null || nothingKept) return
    settings.restoreOwnSettings()
    touch()
  }
</script>

<div class="profiles" role="group" aria-label={t('settings.profile.label')}>
  {#each cards as card (card.id)}
    <button
      type="button"
      class:on={active === card.id}
      aria-pressed={active === card.id}
      aria-labelledby="profile-{card.id}"
      aria-describedby="profile-{card.id}-is"
      data-profile={card.id}
      onclick={() => choose(card.id)}
    >
      <span class="name" id="profile-{card.id}" use:fit={card.name}>{card.name}</span>
      <span class="is" id="profile-{card.id}-is">
        {#if advised === card.id}<span class="advised">{t('settings.profile.advised')}</span>{/if}
        <span class="line">
          {card.texture ? `${card.preset} · ${card.texture}` : card.preset}
        </span>
        <span class="line">{card.mode}</span>
      </span>
    </button>
  {/each}
  <button
    type="button"
    class="own"
    class:on={active === null}
    aria-pressed={active === null}
    aria-labelledby="profile-custom"
    aria-describedby="profile-custom-is"
    data-profile="custom"
    disabled={nothingKept}
    onclick={own}
  >
    <span class="name" id="profile-custom" use:fit={t('settings.profile.custom')}>{t('settings.profile.custom')}</span>
    <span class="is" id="profile-custom-is">
      <span class="line two">
        {active === null
          ? t('settings.profile.custom_now')
          : nothingKept
            ? t('settings.profile.custom_none')
            : t('settings.profile.custom_kept')}
      </span>
    </span>
  </button>
</div>

<style>
  .profiles {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    gap: 10px;
  }
  button {
    position: relative;
    height: var(--profiles-h);
    padding: 11px 14px 0;
    display: flex;
    flex-direction: column;
    justify-content: flex-start;
    gap: 3px;
    text-align: left;
    border-radius: var(--r-panel);
    background: var(--surface-profile);
    box-shadow: inset 0 0 0 1px var(--line);
    transition:
      background-color var(--dur-button) ease,
      transform var(--dur-button-press) var(--ease-out);
  }
  button:hover:not(:disabled, .on) {
    background: var(--ui-hover);
  }
  button:active:not(:disabled, .on) {
    transform: scale(0.985);
  }
  button:disabled {
    cursor: default;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: calc(var(--fs-card-title) * var(--fit, 1));
    font-weight: var(--fw-heavy);
    font-stretch: 118%;
    line-height: 20px;
  }
  .own .name {
    color: var(--mute);
  }
  .own.on .name {
    color: var(--fg);
  }
  .line {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-hint);
    line-height: 17px;
    color: var(--mute);
  }
  .line.two {
    white-space: normal;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }
  /*
   * On the card's top edge, as a legend: the names are of any length ("Производительность"), and inside the card the two
   * would meet.
   */
  .advised {
    position: absolute;
    top: -8px;
    right: 14px;
    z-index: 1;
    padding: 0 7px;
    border-radius: var(--r-pill);
    background: var(--surface-profile-on);
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: var(--fs-badge);
    font-weight: var(--fw-semi);
    line-height: 16px;
    color: var(--ok);
  }
  /* The chosen one has the PLAY button's cut frame: the gradient, and the card over all of it but the edge. */
  .on {
    background: none;
    box-shadow: none;
    isolation: isolate;
  }
  .on::before,
  .on::after {
    --cut: var(--profile-cut);
    content: '';
    position: absolute;
    inset: 0;
    z-index: -1;
    background: var(--grad);
    clip-path: polygon(
      var(--cut) 0,
      100% 0,
      100% calc(100% - var(--cut)),
      calc(100% - var(--cut)) 100%,
      0 100%,
      0 var(--cut)
    );
  }
  .on::after {
    --cut: calc(var(--profile-cut) - 0.9px);
    inset: 1.5px;
    background: var(--surface-profile-on);
  }
</style>
