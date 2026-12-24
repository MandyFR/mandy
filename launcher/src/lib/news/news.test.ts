import { describe, expect, test } from 'vitest'
import { ALL_NEWS, NEWS_FILES, NEWS_LANGS, dueNews, isAfter, latestNews, type News } from './index'

/** What fits the window (NewsDialog) in every language without a scroll bar. */
const LONGEST = { title: 40, lead: 110, name: 24, text: 150 }
const MOST_ITEMS = 7
/** The items' texts together: seven of the longest would not fit. */
const ALL_TEXTS = 760

describe('the files', () => {
  test('one per version, named after it', () => {
    expect(ALL_NEWS.length).toBeGreaterThan(0)
    for (const [path, news] of Object.entries(NEWS_FILES)) {
      expect(path).toBe(`./releases/${news.version}.json`)
      expect(news.version).toMatch(/^\d+\.\d+\.\d+$/)
    }
  })

  test.each(ALL_NEWS.map((news) => [news.version, news] as const))(
    '%s: every language, with the same lines, short enough, as plain text',
    (_version, news) => {
      expect(Object.keys(news.texts).sort()).toEqual([...NEWS_LANGS].sort())
      const { items } = news.texts.en
      expect(items.length).toBeGreaterThan(0)
      expect(items.length).toBeLessThanOrEqual(MOST_ITEMS)
      for (const lang of NEWS_LANGS) {
        const text = news.texts[lang]
        expect(
          text.items.map((item) => item.needs),
          lang,
        ).toEqual(items.map((item) => item.needs))
        expect(text.items.map((item) => item.text).join('').length, lang).toBeLessThanOrEqual(ALL_TEXTS)
        const parts: [keyof typeof LONGEST, string][] = [
          ['title', text.title],
          ['lead', text.lead],
          ...text.items.flatMap((item): [keyof typeof LONGEST, string][] => [
            ['name', item.name],
            ['text', item.text],
          ]),
        ]
        for (const [part, words] of parts) {
          expect(words.trim(), `${lang} ${part}`).toBe(words)
          expect(words, `${lang} ${part}`).not.toBe('')
          expect(words.length, `${lang} ${part}: ${words}`).toBeLessThanOrEqual(LONGEST[part])
          expect(words, `${lang} ${part}`).not.toMatch(/[<>]|https?:|\{/)
          // French typography, as in the locale files.
          if (lang === 'fr') expect(words, part).not.toMatch(/ [:;?!»]|'/)
        }
      }
    },
  )
})

describe('which ones show', () => {
  const news = (version: string): News => ({ version, texts: {} as News['texts'] })
  const all = ['2.3.0', '2.2.0', '2.1.0'].map(news)

  test('versions are compared as numbers', () => {
    expect(isAfter('2.10.0', '2.9.9')).toBe(true)
    expect(isAfter('2.2.0', '2.2.0')).toBe(false)
    expect(isAfter('2.1.4', '2.2.0')).toBe(false)
    expect(isAfter('2.2.0', '')).toBe(true)
  })

  test('by themselves: this version’s own, to a player who comes from an older one', () => {
    expect(dueNews('2.2.0', '2.1.4', all)?.version).toBe('2.2.0')
    expect(dueNews('2.2.0', '', all)?.version).toBe('2.2.0')
    expect(dueNews('2.2.0', '2.2.0', all)).toBeNull()
    // Back to an older launcher, and a version that has none.
    expect(dueNews('2.2.0', '2.3.0', all)).toBeNull()
    expect(dueNews('2.2.1', '2.1.4', all)).toBeNull()
  })

  test('from the button: this version’s, else the last before it, never one to come', () => {
    expect(latestNews('2.2.0', all)?.version).toBe('2.2.0')
    expect(latestNews('2.2.7', all)?.version).toBe('2.2.0')
    expect(latestNews('2.0.0', all)).toBeNull()
  })

  test('the list is sorted, the newest first', () => {
    const versions = ALL_NEWS.map((n) => n.version)
    expect(versions).toEqual([...versions].sort((a, b) => (isAfter(a, b) ? -1 : 1)))
  })
})
