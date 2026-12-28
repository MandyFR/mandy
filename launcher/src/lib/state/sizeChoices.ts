import type { GameDisplay, Hardware, LaunchOptions } from '../backend/types'
import { t } from '../i18n/index.svelte'
import { sizesHere } from '../settings/macSizes'
import { recommendedSetup, sizeName } from './recommended'

/** An output size as a list shows it. */
export interface SizeChoice {
  value: string
  label: string
  /** The heading it stands under: only on a Mac's own screen are there two kinds. */
  group?: string
  /** A word beside it: the one that is advised. */
  note?: string
}

/**
 * The output sizes for the screen the game opens on. On a Mac's own screen those that fill it come first under a heading of
 * their own, the advised one marked, and the others under theirs; on any other screen it is the plain list.
 */
export function sizeChoices(
  sizes: readonly string[],
  launch: Pick<LaunchOptions, 'gameDisplay' | 'resolution'>,
  displays: readonly GameDisplay[] | null,
  hardware: Hardware | null,
): SizeChoice[] {
  const { own, others } = sizesHere(sizes, launch, displays)
  const plain = (value: string): SizeChoice => ({ value, label: sizeName(value) })
  if (own.length === 0) return others.map(plain)
  const advised = recommendedSetup(hardware)?.resolution?.value
  return [
    ...own.map((value) => ({
      ...plain(value),
      group: t('settings.graphics.resolution.group.own'),
      ...(value === advised ? { note: t('settings.profile.advised') } : {}),
    })),
    ...others.map((value) => ({ ...plain(value), group: t('settings.graphics.resolution.group.others') })),
  ]
}
