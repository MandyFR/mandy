/**
 * How a version of Mandy is written for players: a small repair has the number `2.2.602` everywhere, which every launcher
 * can compare, and the name `2.2.6b` (updater.rs, `name_of`: the same rule). Any other version is its own name.
 */
export function versionName(version: string): string {
  const parts = letterOf(version)
  return parts ? `${parts.front}.${parts.last}${parts.letter}` : version
}

/** Whether version `a` of Mandy comes after `b` ('' comes before all): a repair behind its version, before the next. */
export function isAfter(a: string, b: string): boolean {
  const [left, right] = [rank(a), rank(b)]
  for (let i = 0; i < 3; i++) {
    const gap = (left[i] ?? 0) - (right[i] ?? 0)
    if (gap !== 0) return gap > 0
  }
  return false
}

function letterOf(version: string): { front: string; last: number; letter: string } | null {
  const found = /^(\d{1,4}\.\d{1,4})\.(\d{3,4})$/.exec(version)
  const last = Number(found?.[2])
  const at = last % 100
  if (!found || last < 100 || at < 2 || at > 26) return null
  return { front: found[1]!, last: Math.floor(last / 100), letter: String.fromCharCode(96 + at) }
}

function rank(version: string): number[] {
  const numbers = version.split('.').map((part) => Number.parseInt(part, 10) || 0)
  if (!letterOf(version) && numbers[2] !== undefined) numbers[2] *= 100
  return numbers
}
