import { LANGS, type Lang } from '../i18n/index.svelte'

/** What one version's window says, in one language. */
export interface NewsText {
  title: string
  lead: string
  /** What changed, a few words each. One that `needs` something shows only in a launcher that has it. */
  items: { name: string; text: string; needs?: 'liveCount' }[]
}

export interface News {
  /** The version, as released: `2.2.0`. */
  version: string
  /** Not read over yet: a word for the team (a test lists them), nothing the window shows. */
  draft?: boolean
  texts: Record<Lang, NewsText>
}

/**
 * The news of every version that has some: one file per version in `releases/`, named after it, with a text for each of
 * the launcher's languages. Adding a file is all there is to do; news.test.ts refuses one that lacks a language.
 */
const FILES = import.meta.glob<News>('./releases/*.json', { eager: true, import: 'default' })

const numbers = (version: string): number[] => version.split('.').map((part) => Number.parseInt(part, 10) || 0)

/** Whether version `a` comes after `b` ('' comes before all). */
export function isAfter(a: string, b: string): boolean {
  const [left, right] = [numbers(a), numbers(b)]
  for (let i = 0; i < 3; i++) {
    const gap = (left[i] ?? 0) - (right[i] ?? 0)
    if (gap !== 0) return gap > 0
  }
  return false
}

/** Every version's news, the newest first. */
export const ALL_NEWS: readonly News[] = Object.values(FILES).sort((a, b) => (isAfter(a.version, b.version) ? -1 : 1))

/** The files the news come from, by path (for the test of their names). */
export const NEWS_FILES: Readonly<Record<string, News>> = FILES

/** The news to open by hand in a launcher of `version`: its own, else the last before it; null when there is none. */
export function latestNews(version: string, all: readonly News[] = ALL_NEWS): News | null {
  return all.find((news) => !isAfter(news.version, version)) ?? null
}

/**
 * The news to show by themselves: this very version's, to a player who comes from an older one (`seen`, the last
 * version whose news were closed).
 */
export function dueNews(version: string, seen: string, all: readonly News[] = ALL_NEWS): News | null {
  const own = all.find((news) => news.version === version)
  return own && isAfter(version, seen) ? own : null
}

/** The languages a news file must have. */
export const NEWS_LANGS = LANGS
