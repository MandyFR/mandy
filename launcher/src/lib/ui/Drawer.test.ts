import { createRawSnippet } from 'svelte'
import { fireEvent, render, screen } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'
import Drawer from './Drawer.svelte'

const body = createRawSnippet(() => ({ render: () => '<p>Quick rows</p>' }))

function setup(open: boolean) {
  const opener = document.createElement('button')
  opener.textContent = 'open'
  document.body.append(opener)
  opener.focus()
  const onclose = vi.fn()
  const view = render(Drawer, { props: { open, title: 'Quick settings', onclose, children: body } })
  const reopen = (next: boolean) => view.rerender({ open: next, title: 'Quick settings', onclose, children: body })
  return { opener, onclose, reopen, ...view }
}

test('a dialog named by its title, with the content inside', () => {
  setup(true)
  const dialog = screen.getByRole('dialog', { name: 'Quick settings' })
  expect(dialog).toHaveTextContent('Quick rows')
  expect(dialog).toHaveAttribute('aria-modal', 'true')
})

test('closed: not reachable (inert, hidden from the accessibility tree)', () => {
  setup(false)
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  const drawer = document.querySelector('.drawer') as HTMLElement
  expect(drawer).toHaveAttribute('aria-hidden', 'true')
  // jsdom has no `inert` reflection: Svelte then sets a plain property.
  expect(drawer.inert || drawer.hasAttribute('inert')).toBe(true)
})

test('Escape calls onclose', async () => {
  const { onclose } = setup(true)
  await userEvent.setup().keyboard('{Escape}')
  expect(onclose).toHaveBeenCalledOnce()
})

test('Escape that an inner control already used does not close the drawer', () => {
  const { onclose } = setup(true)
  const inner = document.querySelector('.drawer p') as HTMLElement
  inner.addEventListener('keydown', (e) => e.preventDefault())
  inner.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
  expect(onclose).not.toHaveBeenCalled()
})

test('closed: Escape does nothing', async () => {
  const { onclose } = setup(false)
  await userEvent.setup().keyboard('{Escape}')
  expect(onclose).not.toHaveBeenCalled()
})

test('the close button and the veil call onclose', async () => {
  const { onclose } = setup(true)
  const user = userEvent.setup()
  await user.click(screen.getByRole('button', { name: 'Close' }))
  expect(onclose).toHaveBeenCalledTimes(1)
  await user.click(document.querySelector('.veil') as HTMLElement)
  expect(onclose).toHaveBeenCalledTimes(2)
})

test('opening moves the focus into the drawer, closing gives it back to the opener', async () => {
  const { opener, reopen } = setup(false)
  expect(opener).toHaveFocus()
  await reopen(true)
  const dialog = screen.getByRole('dialog')
  expect(dialog.contains(document.activeElement)).toBe(true)
  expect(opener).not.toHaveFocus()
  await reopen(false)
  expect(opener).toHaveFocus()
})

// The drawer waits off to the right of the frame (translateX), and the frame clips with `overflow: hidden`, which a
// focus() can still scroll: without preventScroll the whole interface jumps left by the drawer's width (measured in
// Edge: the frame's scrollLeft went 0 -> 96 and stayed there after closing).
test('opening and closing move the focus without scrolling the frame around the drawer', async () => {
  const { reopen } = setup(false)
  const focus = vi.spyOn(HTMLElement.prototype, 'focus')
  await reopen(true)
  await reopen(false)
  expect(focus.mock.calls.length).toBeGreaterThanOrEqual(2)
  for (const call of focus.mock.calls) expect(call[0]).toEqual({ preventScroll: true })
  focus.mockRestore()
})

test('the Tab wrap moves the focus without scrolling the frame either', async () => {
  const { reopen } = setup(false)
  await reopen(true)
  const close = screen.getByRole('button', { name: 'Close' })
  close.focus()
  const focus = vi.spyOn(HTMLElement.prototype, 'focus')
  // The close button is the first and the last control: Tab from it wraps to itself, through the component's own focus().
  fireEvent.keyDown(close, { key: 'Tab' })
  expect(focus).toHaveBeenCalledTimes(1)
  expect(focus).toHaveBeenCalledWith({ preventScroll: true })
  focus.mockRestore()
})

test('Tab stays inside the open drawer', async () => {
  const { opener, reopen } = setup(false)
  await reopen(true)
  const user = userEvent.setup()
  const dialog = screen.getByRole('dialog')
  for (let i = 0; i < 4; i++) {
    await user.tab()
    expect(dialog.contains(document.activeElement)).toBe(true)
  }
  await user.tab({ shift: true })
  expect(dialog.contains(document.activeElement)).toBe(true)
  expect(opener).not.toHaveFocus()
})

const mixed = createRawSnippet(() => ({
  render: () =>
    '<div><button id="a">a</button><button id="b">b</button><button id="c" tabindex="-1">c</button>' +
    '<button id="d" disabled>d</button><button id="e" hidden>e</button></div>',
}))

test('Tab and Shift+Tab wrap between the first and last really focusable controls', async () => {
  const opener = document.createElement('button')
  document.body.append(opener)
  opener.focus()
  render(Drawer, { props: { open: true, title: 'Quick settings', onclose: () => {}, children: mixed } })
  const user = userEvent.setup()
  const close = screen.getByRole('button', { name: 'Close' })
  const b = document.getElementById('b') as HTMLElement
  // Last tabbable is "b": the roving radios of a Segmented (tabindex -1), disabled and hidden buttons do not count.
  b.focus()
  await user.tab()
  expect(close).toHaveFocus()
  await user.tab({ shift: true })
  expect(b).toHaveFocus()
})

const withHidden = createRawSnippet(() => ({
  render: () =>
    '<div><button id="a">a</button><button id="b">b</button>' +
    '<button id="x" style="display: none">x</button>' +
    '<div style="display: none"><button id="y">y</button></div>' +
    '<button id="z" style="visibility: hidden">z</button>' +
    '<div inert><button id="w">w</button></div></div>',
}))

test('controls hidden by display: none, visibility: hidden or inert do not count as the last tabbable one', async () => {
  const opener = document.createElement('button')
  document.body.append(opener)
  opener.focus()
  render(Drawer, { props: { open: true, title: 'Quick settings', onclose: () => {}, children: withHidden } })
  const b = document.getElementById('b') as HTMLElement
  b.focus()
  // "b" is the last control a Tab can reach: the wrap must happen here, not walk into the hidden ones.
  const notPrevented = await fireEvent.keyDown(b, { key: 'Tab' })
  expect(notPrevented).toBe(false)
  expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus()
})

test('Tab from a tabindex -1 control after the last tabbable one wraps to the first', async () => {
  const opener = document.createElement('button')
  document.body.append(opener)
  opener.focus()
  render(Drawer, { props: { open: true, title: 'Quick settings', onclose: () => {}, children: mixed } })
  // "c" (tabindex -1, e.g. the checked radio of a Segmented that was clicked) comes after "b", the last tabbable one:
  // the browser's own Tab from it would leave the drawer.
  const c = document.getElementById('c') as HTMLElement
  c.focus()
  const notPrevented = await fireEvent.keyDown(c, { key: 'Tab' })
  expect(notPrevented).toBe(false)
  expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus()
})

test('the visibility check stops at the drawer: a Tab reads no style outside it', async () => {
  const opener = document.createElement('button')
  document.body.append(opener)
  opener.focus()
  render(Drawer, { props: { open: true, title: 'Quick settings', onclose: () => {}, children: withHidden } })
  const dialog = screen.getByRole('dialog')
  const read: Element[] = []
  const styleOf = window.getComputedStyle.bind(window)
  const spy = vi.spyOn(window, 'getComputedStyle').mockImplementation((el, pseudo) => {
    read.push(el)
    return styleOf(el, pseudo)
  })
  try {
    const b = document.getElementById('b') as HTMLElement
    b.focus()
    await fireEvent.keyDown(b, { key: 'Tab' })
  } finally {
    spy.mockRestore()
  }
  expect(read.length).toBeGreaterThan(0)
  expect(read.filter((el) => !dialog.contains(el))).toEqual([])
})
