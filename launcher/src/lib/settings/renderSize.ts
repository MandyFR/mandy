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
 * ("default" is the desktop's, which is not read) and for Native, which is the output's own size.
 */
export function renderSize(resolution: string, mode: string): [number, number] | null {
  const size = /^(\d+)x(\d+)$/.exec(resolution)
  const scale = SCALE[mode]
  if (!size || scale === undefined) return null
  const side = (text: string | undefined): number => Math.max(16, Math.round((Number(text) * scale) / 16) * 16)
  return [side(size[1]), side(size[2])]
}
