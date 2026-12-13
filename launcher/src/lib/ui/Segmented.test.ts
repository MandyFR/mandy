import { render, screen } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'
import Segmented from './Segmented.svelte'

const options = [
  { value: 'auto', label: 'Auto' },
  { value: 'off', label: 'Off' },
  { value: 'on', label: 'On' },
]

function setup(value = 'auto') {
  const onchange = vi.fn()
  const view = render(Segmented, { props: { label: 'Motion blur', options, value, onchange } })
  return { onchange, ...view }
}

test('a radiogroup named by its label, one radio per option, the selected one checked', () => {
  setup('off')
  expect(screen.getByRole('radiogroup', { name: 'Motion blur' })).toBeInTheDocument()
  expect(screen.getAllByRole('radio')).toHaveLength(3)
  expect(screen.getByRole('radio', { name: 'Off' })).toHaveAttribute('aria-checked', 'true')
  expect(screen.getByRole('radio', { name: 'Auto' })).toHaveAttribute('aria-checked', 'false')
})

test('only the selected radio is in the tab order', () => {
  setup('off')
  expect(screen.getByRole('radio', { name: 'Off' })).toHaveAttribute('tabindex', '0')
  expect(screen.getByRole('radio', { name: 'On' })).toHaveAttribute('tabindex', '-1')
})

test('ArrowRight selects the next option, calls onchange and moves the focus there', async () => {
  const { onchange } = setup('auto')
  const user = userEvent.setup()
  await user.tab()
  expect(screen.getByRole('radio', { name: 'Auto' })).toHaveFocus()
  await user.keyboard('{ArrowRight}')
  expect(onchange).toHaveBeenCalledExactlyOnceWith('off')
  expect(screen.getByRole('radio', { name: 'Off' })).toHaveFocus()
})

test('ArrowLeft wraps from the first option to the last; ArrowDown goes forward, ArrowUp back', async () => {
  const { onchange, rerender } = setup('auto')
  const user = userEvent.setup()
  const show = (value: string) => rerender({ label: 'Motion blur', options, value, onchange })
  await user.tab()
  await user.keyboard('{ArrowLeft}')
  expect(onchange).toHaveBeenLastCalledWith('on')
  await show('on')
  await user.keyboard('{ArrowDown}')
  expect(onchange).toHaveBeenLastCalledWith('auto')
  await show('auto')
  await user.keyboard('{ArrowUp}')
  expect(onchange).toHaveBeenLastCalledWith('on')
})

test('Home and End jump to the first and the last option', async () => {
  const { onchange, rerender } = setup('off')
  const user = userEvent.setup()
  await user.tab()
  await user.keyboard('{End}')
  expect(onchange).toHaveBeenLastCalledWith('on')
  await rerender({ label: 'Motion blur', options, value: 'on', onchange })
  await user.keyboard('{Home}')
  expect(onchange).toHaveBeenLastCalledWith('auto')
})

test('a click selects; the selected option does not call onchange again', async () => {
  const { onchange } = setup('auto')
  const user = userEvent.setup()
  await user.click(screen.getByRole('radio', { name: 'On' }))
  expect(onchange).toHaveBeenCalledExactlyOnceWith('on')
  await user.click(screen.getByRole('radio', { name: 'Auto' }))
  expect(onchange).toHaveBeenCalledTimes(1)
})

test('aria-checked follows the value prop', async () => {
  const { rerender, onchange } = setup('auto')
  await rerender({ label: 'Motion blur', options, value: 'on', onchange })
  expect(screen.getByRole('radio', { name: 'On' })).toHaveAttribute('aria-checked', 'true')
  expect(screen.getByRole('radio', { name: 'Auto' })).toHaveAttribute('aria-checked', 'false')
})

test('a disabled option is shown with why, cannot be picked, and the arrows step over it', async () => {
  const onchange = vi.fn()
  const list = [
    { value: 'off', label: 'Off' },
    { value: '2x', label: '2×' },
    { value: '3x', label: '3×', disabled: true, title: '2× only' },
    { value: '4x', label: '4×', disabled: true, title: '2× only' },
  ]
  render(Segmented, { props: { label: 'Frame generation', options: list, value: '2x', onchange } })
  const three = screen.getByRole('radio', { name: '3×' })
  expect(three).toBeDisabled()
  expect(three).toHaveAttribute('title', '2× only')
  const user = userEvent.setup()
  await user.click(three)
  expect(onchange).not.toHaveBeenCalled()
  await user.tab()
  expect(screen.getByRole('radio', { name: '2×' })).toHaveFocus()
  await user.keyboard('{ArrowRight}')
  expect(onchange).toHaveBeenLastCalledWith('off')
})
