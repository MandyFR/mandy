/** Each side of the picture the game computes, as a part of the output's (settings.rs `upscaler_mode`). Native is all of it. */
const SCALE: Readonly<Record<string, number>> = {
  'ultra quality': 0.77,
  quality: 2 / 3,
  balanced: 0.58,
  performance: 0.5,
  'ultra performance': 1 / 3,
}

/**
 * The size the game computes before the upscaler makes `resolution` of it, to the nearest multiple of 16 as the game
 * takes it (`size_with`, crates/leonida-hle/src/settings/look.rs); null for a size or a mode that is not known here
 * ("default" is the desktop's, which is not read) and for Native, which is the output's own size. XeSS as the `upscaler`
 * takes nothing under a third of the output: the next multiple of 16, there (`render_side`,
 * crates/leonida-gpu/src/dlss.rs).
 */
export function renderSize(resolution: string, mode: string, upscaler = 'default'): [number, number] | null {
  const size = /^(\d+)x(\d+)$/.exec(resolution)
  const scale = SCALE[mode]
  if (!size || scale === undefined) return null
  const least = (output: number): number => (upscaler === 'xess' ? Math.ceil(output / 48) * 16 : 16)
  const side = (text: string | undefined): number =>
    Math.max(least(Number(text)), Math.round((Number(text) * scale) / 16) * 16)
  return [side(size[1]), side(size[2])]
}
