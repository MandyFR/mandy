import { describe, expect, test } from 'vitest'
import { folderParts, shownFolder } from './savesView'

describe('the folder of a source', () => {
  test.each([
    ['C:\\Users\\Sample\\AppData\\Roaming\\app.sample.game\\data\\7952987A\\saves', 'app.sample.game\\data'],
    ['D:\\Games\\Other\\data\\7952987A\\saves', 'Other\\data'],
    ['D:/Games/Other/data/7952987A/saves', 'Other/data'],
    // A copy is named by its own folder.
    ['C:\\Mandy\\data\\7952987A\\saves-backup-1766000000', '7952987A\\saves-backup-1766000000'],
    ['D:\\data\\7952987A\\saves', 'D:\\data'],
    ['D:\\7952987A\\saves', 'D:'],
  ])('%s keeps its end apart, and nothing is lost', (saves, end) => {
    const parts = folderParts(saves)
    expect(parts[1]).toBe(end)
    expect(parts.join('')).toBe(shownFolder(saves))
  })
})
