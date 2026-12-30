import { describe, expect, test } from 'vitest'
import { isAfter, versionName } from './version'

describe('a repair between two versions', () => {
  test.each([
    ['2.2.602', '2.2.6b'],
    ['2.2.603', '2.2.6c'],
    ['2.2.626', '2.2.6z'],
    ['2.3.1202', '2.3.12b'],
  ])('%s is %s', (number, name) => {
    expect(versionName(number)).toBe(name)
  })

  test.each(['2.2.6', '2.2.10', '2.3.0', '2.2.600', '2.2.601', '2.2.627', '', 'x'])('%s is its own name', (plain) => {
    expect(versionName(plain)).toBe(plain)
  })

  test('it comes behind its version and before the next', () => {
    const order = [
      '',
      '2.2.5',
      '2.2.6',
      '2.2.602',
      '2.2.603',
      '2.2.7',
      '2.2.10',
      '2.2.1002',
      '2.3.0',
      '2.3.102',
      '3.0.0',
    ]
    order.forEach((a, i) => order.forEach((b, k) => expect(isAfter(a, b), `${a} and ${b}`).toBe(i > k)))
  })
})
