<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import { PROFILE_IDS, profileSettings, type ProfileId } from '../../lib/settings/profiles'
  import { settingValue } from '../../lib/settings/rules'
  import { PS5_PRO } from '../../lib/settings/profile'
  import { useStores } from '../../lib/state/context'
  import { recommendedProfile } from '../../lib/state/recommended'
  import { knownDefault } from '../../lib/state/settingsView'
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

  /** What a click on the player's own card puts back, written as on the other cards. */
  const kept = $derived.by(() => {
    const own = active === null ? null : settings.ownSettings
    if (!own) return null
    const upscaler = own.upscaler ?? 'default'
    const name = upscalerName(upscaler, hardware.current)
    const byDefault = knownDefault(settings.definitions.find((d) => d.key === 'upscaler_mode'))
    const mode = own.upscaler_mode === undefined || own.upscaler_mode === 'default' ? byDefault : own.upscaler_mode
    const less = Number.parseInt(own.texture_detail ?? '', 10)
    const preset = presetLabel(own.picture_preset === PS5_PRO ? PS5_PRO : (own.console ?? 'series-s'))
    return {
      preset: less > 0 ? `${preset} · ${t('settings.profile.textures', { level: `−${less}` })}` : preset,
      mode: upscaler === 'off' ? t('settings.profile.no_upscaling') : mode === null ? name : modeLabel(name, mode),
    }
  })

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
    title={kept ? t('settings.profile.custom_kept') : undefined}
    disabled={nothingKept}
    onclick={own}
  >
    <span class="name" id="profile-custom" use:fit={t('settings.profile.custom')}>{t('settings.profile.custom')}</span>
    <span class="is" id="profile-custom-is">
      {#if kept}
        <span class="advised back">{t('settings.profile.custom_back')}</span>
        <span class="line">{kept.preset}</span>
        <span class="line">{kept.mode}</span>
      {:else}
        <span class="line two">
          {active === null ? t('settings.profile.custom_now') : t('settings.profile.custom_none')}
        </span>
      {/if}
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
  .own.on .name,
  .own:not(:disabled) .name {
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
  .advised.back {
    color: var(--fg);
  }
  .on {
    background: var(--surface-profile-on);
    box-shadow: inset 0 0 0 2px var(--accent);
  }
</style>
