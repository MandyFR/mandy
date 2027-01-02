import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { expect, test } from 'vitest'
import { NOTE_PREFIXES, SHADERS_ENDS, parseNote, parseShadersEnd, parseStatusMessage, type NoteId } from './progress'

test('a phase message carries the seconds left', () => {
  expect(parseStatusMessage('@pipelines 340')).toEqual({ type: 'phase', phase: 'pipelines', secondsLeft: 340 })
  expect(parseStatusMessage('@shaders 0')).toEqual({ type: 'phase', phase: 'shaders', secondsLeft: 0 })
})

test('an empty or blank message ends the preparation', () => {
  expect(parseStatusMessage('')).toEqual({ type: 'ended' })
  expect(parseStatusMessage('  ')).toEqual({ type: 'ended' })
})

test('a note keeps the text after "@note " and its id when known', () => {
  expect(parseStatusMessage('@note First start with this pipeline list (94112 pipelines)')).toEqual({
    type: 'note',
    note: 'first_start',
    text: 'First start with this pipeline list (94112 pipelines)',
  })
  expect(parseStatusMessage('@note Something new')).toEqual({ type: 'note', note: null, text: 'Something new' })
})

test('anything else is plain text', () => {
  expect(parseStatusMessage('Starting PLAY')).toEqual({ type: 'text', text: 'Starting PLAY' })
  expect(parseStatusMessage('@pipelines x')).toEqual({ type: 'text', text: '@pipelines x' })
  expect(parseStatusMessage('@pipelines 12 extra')).toEqual({ type: 'text', text: '@pipelines 12 extra' })
  expect(parseStatusMessage('@noteworthy')).toEqual({ type: 'text', text: '@noteworthy' })
  // The backend never forwards "@progress" (process.rs keeps it for the bar and drops it from the log).
  expect(parseStatusMessage('@progress pipelines 1 2 3')).toEqual({
    type: 'text',
    text: '@progress pipelines 1 2 3',
  })
})

test('each of the six note prefixes gives its id', () => {
  const cases: [string, NoteId][] = [
    ['First start with this pipeline list', 'first_start'],
    ['The pipeline list is made', 'list_made'],
    ["The pipeline list's precompile", 'made_again'],
    ['Another first start is making', 'other_process'],
    ['pipelines: the list was made before', 'made_before'],
    ['pipelines: the game met pipelines while playing', 'met_while_playing'],
  ]
  for (const [prefix, id] of cases) {
    expect(parseNote(prefix)).toBe(id)
    expect(parseNote(`  ${prefix} (more words)`)).toBe(id)
  }
  expect(parseNote('Something new')).toBeNull()
  expect(parseNote('the first start with this pipeline list')).toBeNull()
})

test('the note prefixes are the ones process.rs first_start_note matches, in order', () => {
  const source = readFileSync(resolve(process.cwd(), 'src-tauri/src/process.rs'), 'utf8')
  const body = /fn first_start_note\(text: &str\) -> bool \{([\s\S]*?)\n\}/.exec(source)?.[1]
  expect(body).toBeDefined()
  const array = /\[([\s\S]*?)\]\s*\.iter\(\)/.exec(body ?? '')?.[1] ?? ''
  const strings = [...array.matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((m) => m[1])
  expect(strings).toHaveLength(6)
  expect(strings).toEqual(Object.values(NOTE_PREFIXES))
})

test('a shader preparation that left the pipeline list unmade is read by its whole end message', () => {
  expect(parseShadersEnd("Prepare Shaders ended: the pipeline list's precompile failed")).toBe('failed')
  expect(parseShadersEnd("Prepare Shaders ended: the pipeline list's precompile was stopped")).toBe('stopped')
  // It begins as the failed one does: only the whole message tells them apart.
  expect(
    parseShadersEnd(
      "Prepare Shaders ended: the pipeline list's precompile failed twice on this PC; it is not tried again until the driver or the pipeline list changes, or the shader cache is cleared",
    ),
  ).toBe('gave_up')
  expect(
    parseShadersEnd(
      "Prepare Shaders ended: the pipeline list's precompile failed for the second time; it is not tried again until the driver or the pipeline list changes, or the shader cache is cleared",
    ),
  ).toBe('last_try')
  expect(
    parseShadersEnd(
      "Prepare Shaders ended: the pipeline list's precompile failed; the next start does not try it again, a later one does",
    ),
  ).toBe('rests')
  expect(parseShadersEnd("Prepare Shaders ended: the pipeline list's precompile failed twice on this PC")).toBeNull()
  expect(parseShadersEnd("Prepare Shaders ended: the pipeline list's precompile could not start")).toBe('not_started')
  expect(parseShadersEnd('Prepare Shaders finished')).toBeNull()
  expect(parseShadersEnd('Operation canceled')).toBeNull()
  expect(parseShadersEnd('')).toBeNull()
})

test('the shader preparation ends are the ones process.rs sends (Unmade::message)', () => {
  const source = readFileSync(resolve(process.cwd(), 'src-tauri/src/process.rs'), 'utf8')
  for (const text of Object.values(SHADERS_ENDS)) expect(source).toContain(`"${text}"`)
})
