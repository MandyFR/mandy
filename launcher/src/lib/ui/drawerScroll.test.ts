import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createRawSnippet } from 'svelte'
import { fireEvent, render, screen } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { expect, test } from 'vitest'
import Drawer from './Drawer.svelte'

// The frame clips what is taller than the window: the drawer's content scrolls in a body of its own, under the title and
// the close button.

const source = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'Drawer.svelte'), 'utf8')
const css = (/<style[^>]*>([\s\S]*?)<\/style>/.exec(source)?.[1] ?? '').replace(/\/\*[\s\S]*?\*\//g, '')
const rule = (selector: string): Record<string, string> => {
  const found = new RegExp(`(?:^|\\})\\s*${selector.replace('.', '\\.')}\\s*\\{([^{}]*)\\}`).exec(css)?.[1] ?? ''
  return Object.fromEntries(
    found
      .split(';')
      .map((line) => line.split(':').map((part) => part.trim()))
      .filter((parts) => parts.length === 2),
  )
}

test('the body takes the height that is left and scrolls in it, alone', () => {
  expect(rule('.body')).toMatchObject({
    flex: '1',
    'min-height': '0',
    'overflow-y': 'auto',
    'overscroll-behavior': 'contain',
  })
  // A row at its foot (`margin-top: auto`) stays there while the content is short.
  expect(rule('.body')).toMatchObject({ display: 'flex', 'flex-direction': 'column' })
  expect(rule('.drawer')).not.toHaveProperty('overflow')
})

test('its scroll bar stands at the edge: the room at the right and at the foot is inside the body', () => {
  expect(rule('.drawer').padding).toBe('var(--drawer-top) 0 0')
  expect(rule('.body').padding).toBe('0 calc(var(--drawer-pad) - 8px) var(--drawer-pad) var(--drawer-pad)')
  expect(rule('.body')['scrollbar-gutter']).toBe('stable')
  expect(rule('h3').padding).toBe('0 var(--drawer-pad)')
})

const rows = createRawSnippet(() => ({
  render: () => '<div><button id="top">top</button><button id="end">end</button></div>',
}))

function setup(open = true) {
  const props = (next: boolean) => ({ open: next, title: 'Quick settings', onclose: () => {}, children: rows })
  const view = render(Drawer, { props: props(open) })
  const body = document.querySelector('.drawer .body') as HTMLElement
  return { body, show: (next: boolean) => view.rerender(props(next)) }
}

/** What jsdom does not lay out: the body from 100 to 500 in the window, at `zoom`, and `end` at `top`..`bottom`. */
function layOut(body: HTMLElement, zoom: number, top: number, bottom: number): HTMLElement {
  const end = document.getElementById('end') as HTMLElement
  body.getBoundingClientRect = () => new DOMRect(0, 100, 300, 400)
  Object.defineProperty(body, 'offsetHeight', { value: 400 / zoom })
  end.getBoundingClientRect = () => new DOMRect(0, top, 80, bottom - top)
  return end
}

test('the title and the close button stay above it, the content is in it', () => {
  const { body } = setup()
  expect(body).toContainElement(document.getElementById('end'))
  expect(body).not.toContainElement(screen.getByRole('button', { name: 'Close' }))
  expect(body).not.toContainElement(screen.getByRole('heading', { name: 'Quick settings' }))
})

test('opening gives the body the focus: Page Down and the arrows scroll it with nothing chosen yet', () => {
  const { body } = setup()
  expect(body).toHaveFocus()
})

test('Tab goes from the body to its first control, Shift+Tab to the close button', async () => {
  const { body } = setup()
  const user = userEvent.setup()
  await user.tab()
  expect(document.getElementById('top')).toHaveFocus()
  body.focus()
  await user.tab({ shift: true })
  expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus()
})

test('opened again it begins at the top', async () => {
  const { body, show } = setup()
  body.scrollTop = 240
  await show(false)
  await show(true)
  expect(body.scrollTop).toBe(0)
})

test.each([
  ['below', 1, 560, 590, 100, 198],
  ['above', 1, 40, 70, 300, 232],
  // The frame is zoomed: the window's pixels are not those the body scrolls by.
  ['below, at a zoom of 0.5', 0.5, 560, 590, 100, 288],
])('the Tab wrap brings a control %s into view, in the body alone', async (_, zoom, top, bottom, from, to) => {
  const { body } = setup()
  const end = layOut(body, zoom, top, bottom)
  body.scrollTop = from
  screen.getByRole('button', { name: 'Close' }).focus()
  await fireEvent.keyDown(document.activeElement as HTMLElement, { key: 'Tab', shiftKey: true })
  expect(end).toHaveFocus()
  expect(body.scrollTop).toBe(to)
  for (let box = body.parentElement; box; box = box.parentElement) expect(box.scrollTop).toBe(0)
})

test('a control in view is left where it is', async () => {
  const { body } = setup()
  layOut(body, 1, 200, 230)
  body.scrollTop = 120
  screen.getByRole('button', { name: 'Close' }).focus()
  await fireEvent.keyDown(document.activeElement as HTMLElement, { key: 'Tab', shiftKey: true })
  expect(body.scrollTop).toBe(120)
})
