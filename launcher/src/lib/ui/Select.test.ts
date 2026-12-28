import { fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, test, vi } from 'vitest'
import Select from './Select.svelte'

const options = [
  { value: 'native', label: 'Native' },
  { value: 'quality', label: 'Quality' },
  { value: 'balanced', label: 'Balanced' },
]

function setup(value = 'native') {
  const onchange = vi.fn()
  const view = render(Select, { props: { label: 'Mode', options, value, onchange } })
  return { onchange, ...view }
}

const combo = () => screen.getByRole('combobox', { name: 'Mode' })

test('shows the label of the current value, list closed', () => {
  setup('quality')
  expect(combo()).toHaveTextContent('Quality')
  expect(combo()).toHaveAttribute('aria-expanded', 'false')
  expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
})

test('Enter opens the list with the current value active', async () => {
  setup('quality')
  const user = userEvent.setup()
  await user.tab()
  await user.keyboard('{Enter}')
  expect(combo()).toHaveAttribute('aria-expanded', 'true')
  const list = screen.getByRole('listbox', { name: 'Mode' })
  expect(list).toBeInTheDocument()
  expect(screen.getByRole('option', { name: 'Quality' })).toHaveAttribute('aria-selected', 'true')
  expect(combo()).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: 'Quality' }).id)
})

test('ArrowDown then Enter picks the next option and closes the list', async () => {
  const { onchange } = setup('native')
  const user = userEvent.setup()
  await user.tab()
  await user.keyboard('{Enter}')
  await user.keyboard('{ArrowDown}')
  await user.keyboard('{Enter}')
  expect(onchange).toHaveBeenCalledExactlyOnceWith('quality')
  expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
  expect(combo()).toHaveFocus()
})

test('Escape closes without a change and keeps the focus on the button', async () => {
  const { onchange } = setup('native')
  const user = userEvent.setup()
  await user.tab()
  await user.keyboard('{Enter}')
  await user.keyboard('{ArrowDown}')
  await user.keyboard('{Escape}')
  expect(onchange).not.toHaveBeenCalled()
  expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
  expect(combo()).toHaveFocus()
})

test('Escape in an open list is marked as used, so a parent that listens for it can skip it', async () => {
  setup('native')
  const seen: { key: string; used: boolean }[] = []
  const outer = (e: KeyboardEvent) => seen.push({ key: e.key, used: e.defaultPrevented })
  window.addEventListener('keydown', outer)
  const user = userEvent.setup()
  await user.tab()
  await user.keyboard('{Enter}')
  await user.keyboard('{Escape}')
  window.removeEventListener('keydown', outer)
  expect(seen.find((e) => e.key === 'Escape')).toEqual({ key: 'Escape', used: true })
})

test('the active option stops at both ends; Home and End jump', async () => {
  const { onchange, rerender } = setup('native')
  const user = userEvent.setup()
  await user.tab()
  await user.keyboard('{ArrowDown}')
  expect(screen.getByRole('listbox')).toBeInTheDocument()
  await user.keyboard('{End}{ArrowDown}{Enter}')
  expect(onchange).toHaveBeenLastCalledWith('balanced')
  await rerender({ label: 'Mode', options, value: 'balanced', onchange })
  await user.keyboard('{ArrowUp}{Home}{ArrowUp}{Enter}')
  expect(onchange).toHaveBeenLastCalledWith('native')
})

test('a click on an option picks it; choosing the current value changes nothing', async () => {
  const { onchange } = setup('native')
  const user = userEvent.setup()
  await user.click(combo())
  await user.click(screen.getByRole('option', { name: 'Balanced' }))
  expect(onchange).toHaveBeenCalledExactlyOnceWith('balanced')
  await user.click(combo())
  await user.click(screen.getByRole('option', { name: 'Native' }))
  expect(onchange).toHaveBeenCalledTimes(1)
})

test('a press outside closes the list, even when nothing takes the focus', async () => {
  setup('native')
  await userEvent.setup().click(combo())
  expect(screen.getByRole('listbox')).toBeInTheDocument()
  fireEvent.pointerDown(document.body)
  expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
})

test('a click on another control closes the list', async () => {
  setup('native')
  const user = userEvent.setup()
  await user.click(combo())
  await user.click(document.body)
  expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
})

// The list lives in the top layer (Popover API), so a scrolling panel around the button cannot clip it. jsdom has no
// Popover API: the tests give the two methods and check what the component asks of them
// (jsdom hides an element with a popover attribute that is not open, hence `hidden: true` below).
function stubPopover() {
  const shown: HTMLElement[] = []
  const hidden: HTMLElement[] = []
  const proto = HTMLElement.prototype as unknown as Record<string, unknown>
  proto.showPopover = function (this: HTMLElement) {
    shown.push(this)
  }
  proto.hidePopover = function (this: HTMLElement) {
    hidden.push(this)
  }
  return { shown, hidden }
}

function buttonRect(rect: Partial<DOMRect>) {
  const full = { left: 0, top: 0, width: 150, height: 32, right: 150, bottom: 32, x: 0, y: 0, ...rect }
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({ ...full, toJSON: () => full })
}

afterEach(() => {
  vi.restoreAllMocks()
  const proto = HTMLElement.prototype as unknown as Record<string, unknown>
  delete proto.showPopover
  delete proto.hidePopover
})

test('the list is a manual popover in the top layer, placed under the button from its rect', async () => {
  const popover = stubPopover()
  buttonRect({ left: 40, top: 100, width: 150, bottom: 132 })
  setup('native')
  await userEvent.setup().click(combo())
  const list = screen.getByRole('listbox', { hidden: true })
  expect(list).toHaveAttribute('popover', 'manual')
  expect(popover.shown).toEqual([list])
  expect(list.style.left).toBe('40px')
  expect(list.style.top).toBe('136px')
  expect(list.style.minWidth).toBe('150px')
})

test('with no room below, the list opens above the button', async () => {
  stubPopover()
  vi.spyOn(window, 'innerHeight', 'get').mockReturnValue(300)
  buttonRect({ left: 10, top: 250, bottom: 282 })
  setup('native')
  await userEvent.setup().click(combo())
  const list = screen.getByRole('listbox', { hidden: true })
  expect(list.style.bottom).toBe('54px')
  expect(list.style.top).toBe('')
})

test('a list wider than the room to the right of the button is moved left once it is measured', async () => {
  stubPopover()
  vi.spyOn(window, 'innerWidth', 'get').mockReturnValue(1000)
  const rect = (r: Partial<DOMRect>) => {
    const full = { left: 0, top: 0, width: 0, height: 32, right: 0, bottom: 32, x: 0, y: 0, ...r }
    return { ...full, toJSON: () => full }
  }
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    return this.getAttribute('role') === 'listbox' ? rect({ left: 900, width: 320 }) : rect({ left: 900, width: 90 })
  })
  // The list is placed by its layout width (offsetWidth), the button's zoom is rect width over offsetWidth (1 here).
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(function (this: HTMLElement) {
    return this.getAttribute('role') === 'listbox' ? 320 : this.classList.contains('select') ? 90 : 0
  })
  setup('native')
  await userEvent.setup().click(combo())
  const list = screen.getByRole('listbox', { hidden: true })
  await waitFor(() => expect(list.style.left).toBe(`${1000 - 16 - 320}px`))
  expect(list.style.maxWidth).toBe(`${1000 - 32}px`)
})

test('a scroll of something around the button closes the list; a scroll inside the list does not', async () => {
  stubPopover()
  const view = setup('native')
  await userEvent.setup().click(combo())
  fireEvent.scroll(screen.getByRole('listbox', { hidden: true }))
  expect(screen.getByRole('listbox', { hidden: true })).toBeInTheDocument()
  fireEvent.scroll(view.container)
  expect(screen.queryByRole('listbox', { hidden: true })).not.toBeInTheDocument()
})

test('a resize of the window closes the list', async () => {
  stubPopover()
  setup('native')
  await userEvent.setup().click(combo())
  fireEvent(window, new Event('resize'))
  expect(screen.queryByRole('listbox', { hidden: true })).not.toBeInTheDocument()
})

test('a click without a pointer (detail 0: Narrator, UI Automation invoke) opens and closes the list', async () => {
  setup()
  await fireEvent.click(combo(), { detail: 0 })
  expect(combo()).toHaveAttribute('aria-expanded', 'true')
  await fireEvent.click(combo(), { detail: 0 })
  expect(combo()).toHaveAttribute('aria-expanded', 'false')
})

test('Enter on the button opens the list once: no second click from the same key press', async () => {
  setup()
  const user = userEvent.setup()
  await user.tab()
  await user.keyboard('{Enter}')
  expect(combo()).toHaveAttribute('aria-expanded', 'true')
  await user.keyboard('{ArrowDown}{Enter}')
  expect(combo()).toHaveAttribute('aria-expanded', 'false')
})

// The list's entry animation starts at scale(.98): `getBoundingClientRect` then reports 2 % less than its layout width
// (measured in Edge: 147 against 150), and a list that was kept 16 px from the window's right edge from that width
// ended up 3 px over it. The layout width (`offsetWidth`, in the frame's pixels) is not scaled by the animation.
test('the list is kept inside the window by its layout width, not by its width while it scales in', async () => {
  const widthOf = (el: Element): number =>
    el.classList.contains('menu') ? 300 : el.classList.contains('select') ? 80 : 0
  const offsetWidth = vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return widthOf(this)
  })
  const rect = vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    const scaled = this.classList.contains('menu') ? 0.98 : 1
    const width = widthOf(this) * scaled
    const left = this.classList.contains('select') ? 900 : 0
    return { left, top: 100, bottom: 130, right: left + width, width, height: 30, x: left, y: 100, toJSON: () => ({}) }
  })
  try {
    setup()
    await fireEvent.click(combo(), { detail: 1 })
    const list = screen.getByRole('listbox', { name: 'Mode' })
    await waitFor(() => expect(list.style.left).toBe(`${window.innerWidth - 16 - 300}px`))
  } finally {
    offsetWidth.mockRestore()
    rect.mockRestore()
  }
})

test('headings part the options, are none themselves, and a word can stand beside an option', async () => {
  const onchange = vi.fn()
  const sizes = [
    { value: 'auto', label: 'Auto' },
    { value: 'a', label: '2304 × 1440', group: 'This screen', note: 'Recommended' },
    { value: 'b', label: '1728 × 1080', group: 'This screen' },
    { value: 'c', label: '2560 × 1440', group: 'Others' },
  ]
  render(Select, { props: { label: 'Mode', options: sizes, value: 'auto', onchange } })
  const user = userEvent.setup()
  await user.tab()
  await user.keyboard('{Enter}')
  const lines = [...screen.getByRole('listbox').querySelectorAll('li')].map((li) => li.textContent?.trim())
  expect(lines).toEqual(['Auto', 'This screen', '2304 × 1440 Recommended', '1728 × 1080', 'Others', '2560 × 1440'])
  expect(screen.getAllByRole('option')).toHaveLength(4)
  expect(screen.getByRole('option', { name: '2560 × 1440' })).toHaveAccessibleDescription('Others')
  // The keyboard goes from option to option, over the headings.
  await user.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}{Enter}')
  expect(onchange).toHaveBeenCalledExactlyOnceWith('c')
})
