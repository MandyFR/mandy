import { render, screen } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'
import Stepper from './Stepper.svelte'

const steps = (...values: string[]) => values.map((value) => ({ value, label: value.toUpperCase() }))

function setup(values: string[], value: string, fromAuto?: string) {
  const onchange = vi.fn()
  const { container } = render(Stepper, { label: 'Detail', options: steps(...values), value, fromAuto, onchange })
  const [less, more] = [...container.querySelectorAll<HTMLButtonElement>('button.go')]
  return {
    onchange,
    slider: screen.getByRole('slider', { name: 'Detail' }),
    less: less!,
    more: more!,
    bars: [...container.querySelectorAll<HTMLButtonElement>('.bars button')],
    user: userEvent.setup(),
  }
}

test('one slider named by its label, whose value is said in words', () => {
  const { slider } = setup(['low', 'medium', 'high'], 'medium')
  expect(slider).toHaveAttribute('aria-valuenow', '1')
  expect(slider).toHaveAttribute('aria-valuemin', '0')
  expect(slider).toHaveAttribute('aria-valuemax', '2')
  expect(slider).toHaveAttribute('aria-valuetext', 'MEDIUM')
  // The arrows and the bars are for the pointer: nothing else is in the order of Tab, or read.
  expect(screen.queryByRole('button')).not.toBeInTheDocument()
})

test('the keyboard: Right and Up a step up, Left and Down a step down, Home and End to the ends', async () => {
  const { slider, onchange, user } = setup(['a', 'b', 'c', 'd', 'e'], 'c')
  await user.tab()
  expect(slider).toHaveFocus()
  await user.keyboard('{ArrowRight}{ArrowUp}{ArrowLeft}{ArrowDown}{Home}{End}')
  expect(onchange.mock.calls.flat()).toEqual(['d', 'd', 'b', 'b', 'a', 'e'])
})

test('the ends: the arrow there is off, and a key does nothing', async () => {
  const { less, more, onchange, slider, user } = setup(['a', 'b'], 'a')
  expect(less).toBeDisabled()
  expect(more).toBeEnabled()
  slider.focus()
  await user.keyboard('{ArrowLeft}{Home}')
  expect(onchange).not.toHaveBeenCalled()
})

test('a press on an arrow or a bar, which leaves the focus on the slider', async () => {
  const { more, bars, slider, onchange, user } = setup(['a', 'b', 'c'], 'a')
  await user.click(more)
  expect(onchange).toHaveBeenLastCalledWith('b')
  expect(slider).toHaveFocus()
  await user.click(bars[2]!)
  expect(onchange).toHaveBeenLastCalledWith('c')
  expect(slider).toHaveFocus()
})

test.each([
  [['a', 'b', 'c'], 'a', [true, false, false]],
  [['a', 'b', 'c'], 'c', [true, true, true]],
  [['off', 'b', 'c'], 'off', [false, false]],
  [['off', 'b', 'c'], 'b', [true, false]],
  [['default', 'b', 'c'], 'default', [false, false]],
  [['default', 'off', 'b', 'c'], 'off', [false, false]],
  [['default', 'off', 'b', 'c'], 'c', [true, true]],
])('%j at %s lights %j: "Auto" and "Off" are no step', (values, value, lit) => {
  const { bars } = setup(values, value)
  expect(bars.map((bar) => bar.classList.contains('on'))).toEqual(lit)
})

test('from "Auto", the first step goes to what the game does by itself; back from there, to the one before', async () => {
  const { slider, onchange, user } = setup(['default', '4', '8', '16', '32'], 'default', '16')
  slider.focus()
  await user.keyboard('{ArrowRight}')
  expect(onchange).toHaveBeenLastCalledWith('16')
  await user.keyboard('{ArrowLeft}')
  expect(onchange).toHaveBeenCalledTimes(1)
})
