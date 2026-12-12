import { createRawSnippet } from 'svelte'
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'
import Button from './Button.svelte'
import Notice from './Notice.svelte'
import ProgressRing from './ProgressRing.svelte'
import Tooltip from './Tooltip.svelte'

const text = (s: string) => createRawSnippet(() => ({ render: () => `<span>${s}</span>` }))

test('Button: click calls onclick; disabled does not', async () => {
  const onclick = vi.fn()
  const view = render(Button, { props: { variant: 'primary', onclick, children: text('Go') } })
  const user = userEvent.setup()
  await user.click(screen.getByRole('button', { name: 'Go' }))
  expect(onclick).toHaveBeenCalledOnce()
  await view.rerender({ variant: 'primary', disabled: true, onclick, children: text('Go') })
  await user.click(screen.getByRole('button', { name: 'Go' }))
  expect(onclick).toHaveBeenCalledOnce()
})

test('Button: the variant is a class', () => {
  render(Button, { props: { variant: 'danger', onclick: () => {}, children: text('Clear') } })
  expect(screen.getByRole('button')).toHaveClass('danger')
})

test('Notice: error is an alert with title, body, actions and a dismiss button', async () => {
  const run = vi.fn()
  const ondismiss = vi.fn()
  render(Notice, {
    props: {
      tone: 'error',
      title: 'The game closed unexpectedly',
      body: 'Memory access error',
      actions: [{ label: 'Open the console', onclick: run }],
      ondismiss,
    },
  })
  const alert = screen.getByRole('alert')
  expect(alert).toHaveTextContent('The game closed unexpectedly')
  expect(alert).toHaveTextContent('Memory access error')
  const user = userEvent.setup()
  await user.click(screen.getByRole('button', { name: 'Open the console' }))
  expect(run).toHaveBeenCalledOnce()
  await user.click(screen.getByRole('button', { name: 'Dismiss' }))
  expect(ondismiss).toHaveBeenCalledOnce()
})

test('Notice: info and warn are polite status regions; no dismiss without ondismiss', () => {
  render(Notice, { props: { tone: 'warn', title: 'Careful' } })
  expect(screen.getByRole('status')).toHaveTextContent('Careful')
  expect(screen.queryByRole('button')).not.toBeInTheDocument()
})

test('ProgressRing: determinate value is a percentage; null is indeterminate', async () => {
  const view = render(ProgressRing, { props: { value: 0.25, label: 'Checking' } })
  const ring = screen.getByRole('progressbar', { name: 'Checking' })
  expect(ring).toHaveAttribute('aria-valuenow', '25')
  await view.rerender({ value: null, label: 'Checking' })
  const spinning = screen.getByRole('progressbar', { name: 'Checking' })
  expect(spinning).not.toHaveAttribute('aria-valuenow')
  expect(spinning.querySelector('.loop')).not.toBeNull()
})

test('ProgressRing: the size is the box of the ring', () => {
  const { container } = render(ProgressRing, { props: { value: 0.5, size: 40, label: 'x' } })
  const svg = container.querySelector('svg') as SVGElement
  expect(svg.getAttribute('width')).toBe('40')
  expect(svg.getAttribute('height')).toBe('40')
})

test('Tooltip: the text describes the wrapped control and shows on focus', async () => {
  const btn = createRawSnippet(() => ({ render: () => '<button>Help</button>' }))
  render(Tooltip, { props: { text: 'Explains the thing', children: btn } })
  const button = screen.getByRole('button', { name: 'Help' })
  const tip = screen.getByRole('tooltip')
  expect(tip).toHaveTextContent('Explains the thing')
  expect(button).toHaveAccessibleDescription('Explains the thing')
  expect(tip.parentElement).not.toHaveAttribute('data-open')
  await userEvent.setup().tab()
  expect(tip.parentElement).toHaveAttribute('data-open')
})

test('Notice: two actions with the same label are both shown and both work', async () => {
  const first = vi.fn()
  const second = vi.fn()
  render(Notice, {
    props: {
      tone: 'warn',
      title: 'Two folders',
      actions: [
        { label: 'Open', onclick: first },
        { label: 'Open', onclick: second },
      ],
    },
  })
  const buttons = screen.getAllByRole('button', { name: 'Open' })
  expect(buttons).toHaveLength(2)
  const user = userEvent.setup()
  await user.click(buttons[1] as HTMLElement)
  expect(second).toHaveBeenCalledOnce()
  expect(first).not.toHaveBeenCalled()
})

test('Tooltip: a control that replaces the first one is described too, and the old one is not', async () => {
  const btn = createRawSnippet(() => ({ render: () => '<button>Help</button>' }))
  render(Tooltip, { props: { text: 'Explains the thing', children: btn } })
  const old = screen.getByRole('button', { name: 'Help' })
  const next = document.createElement('button')
  next.textContent = 'Other'
  old.replaceWith(next)
  await waitFor(() => expect(next).toHaveAccessibleDescription('Explains the thing'))
  expect(old).not.toHaveAttribute('aria-describedby')
})

test('Tooltip: Escape that a control inside already used leaves the tip alone', async () => {
  const btn = createRawSnippet(() => ({ render: () => '<button>Help</button>' }))
  render(Tooltip, { props: { text: 'Explains the thing', children: btn } })
  const button = screen.getByRole('button', { name: 'Help' })
  const tip = screen.getByRole('tooltip').parentElement as HTMLElement
  button.addEventListener('keydown', (e) => e.preventDefault())
  await userEvent.setup().tab()
  expect(tip).toHaveAttribute('data-open')
  await fireEvent.keyDown(button, { key: 'Escape' })
  expect(tip).toHaveAttribute('data-open')
})

test('Tooltip: Escape hides the tip and marks the key as used for what is behind it (a drawer)', async () => {
  const btn = createRawSnippet(() => ({ render: () => '<button>Help</button>' }))
  render(Tooltip, { props: { text: 'Explains the thing', children: btn } })
  const tip = screen.getByRole('tooltip').parentElement as HTMLElement
  const behind = vi.fn((e: KeyboardEvent) => e.defaultPrevented)
  const onkeydown = (e: KeyboardEvent): void => {
    if (e.key === 'Escape') behind(e)
  }
  window.addEventListener('keydown', onkeydown)
  const user = userEvent.setup()
  await user.tab()
  await user.keyboard('{Escape}')
  window.removeEventListener('keydown', onkeydown)
  expect(tip).not.toHaveAttribute('data-open')
  expect(behind).toHaveBeenCalledOnce()
  expect(behind).toHaveReturnedWith(true)
})
