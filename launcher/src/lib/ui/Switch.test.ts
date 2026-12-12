import { render, screen } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'
import Switch from './Switch.svelte'

test('role switch named by its label, aria-checked follows checked', async () => {
  const { rerender } = render(Switch, { props: { label: 'MFG Unlocker', checked: false, onchange: () => {} } })
  const sw = screen.getByRole('switch', { name: 'MFG Unlocker' })
  expect(sw).toHaveAttribute('aria-checked', 'false')
  await rerender({ label: 'MFG Unlocker', checked: true, onchange: () => {} })
  expect(sw).toHaveAttribute('aria-checked', 'true')
})

test('Space calls onchange with the opposite value', async () => {
  const onchange = vi.fn()
  render(Switch, { props: { label: 'x', checked: false, onchange } })
  const user = userEvent.setup()
  await user.tab()
  expect(screen.getByRole('switch')).toHaveFocus()
  await user.keyboard(' ')
  expect(onchange).toHaveBeenCalledExactlyOnceWith(true)
})

test('a click on a checked switch asks for false', async () => {
  const onchange = vi.fn()
  render(Switch, { props: { label: 'x', checked: true, onchange } })
  await userEvent.setup().click(screen.getByRole('switch'))
  expect(onchange).toHaveBeenCalledExactlyOnceWith(false)
})

test('disabled ignores the keyboard and the mouse', async () => {
  const onchange = vi.fn()
  render(Switch, { props: { label: 'x', checked: false, disabled: true, onchange } })
  const user = userEvent.setup()
  await user.tab()
  await user.keyboard(' ')
  await user.click(screen.getByRole('switch'))
  expect(onchange).not.toHaveBeenCalled()
  expect(screen.getByRole('switch')).toBeDisabled()
})
