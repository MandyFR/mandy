import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { afterEach, describe, expect, test } from 'vitest'
import type { SavesAnswer } from '../backend/types'
import { LANGS, i18n } from '../i18n/index.svelte'
import { savesSentence } from './savesAnswer'

afterEach(() => i18n.setLang('en'))

/** The codes the backend sends (pcsetup.rs, `SavesAnswer` made from what was done or refused). */
function codes(): SavesAnswer['code'][] {
  const rust = readFileSync(join(process.cwd(), 'src-tauri', 'src', 'pcsetup.rs'), 'utf8')
  const made = [...rust.matchAll(/=> \("(\w+)", |code: "(\w+)"/g)].map((m) => m[1] ?? m[2])
  return [...new Set(made)] as SavesAnswer['code'][]
}

describe('what the backend answers about the saves', () => {
  test('every code it sends has its sentence in every language, with the folder or what Windows said', () => {
    expect(codes().length).toBeGreaterThan(10)
    for (const code of codes()) {
      const said = LANGS.map((lang) => {
        i18n.setLang(lang)
        return savesSentence({ code, folder: 'D:\\Saves', listed: true, detail: 'os error 5' })
      })
      expect(new Set(said).size, code).toBe(LANGS.length)
      for (const text of said) expect(text, code).not.toMatch(/[{}]|undefined/)
    }
  })

  test('one save put back says so of that save alone', () => {
    const kept = 'C:\\Mandy\\data\\7952987A\\saves-set-aside\\SARC0001~x.1'
    const said = (folder: string | null) => savesSentence({ code: 'putBack', folder, listed: true, detail: null })
    expect(said(kept)).toBe(`The save is back in its place. The one it replaced is kept in ${kept}.`)
    expect(said(null)).toBe('The save is back in its place.')
  })

  test('an import says where the saves of before are, when there were some', () => {
    i18n.setLang('fr')
    const kept = 'C:\\Mandy\\data\\7952987A\\saves-backup-1766000000'
    expect(savesSentence({ code: 'imported', folder: kept, listed: true, detail: null })).toBe(
      `Sauvegardes importées. Celles que tu avais sont gardées dans ${kept}\u00a0; elles sont aussi dans la liste.`,
    )
    // What was there had no save of the story: the list does not show it, and nothing says that it does.
    expect(savesSentence({ code: 'imported', folder: kept, listed: false, detail: null })).toBe(
      `Sauvegardes importées. Ce qu’il y avait avant est gardé dans ${kept}.`,
    )
    expect(savesSentence({ code: 'imported', folder: null, listed: false, detail: null })).toBe(
      'Sauvegardes importées.',
    )
  })
})
