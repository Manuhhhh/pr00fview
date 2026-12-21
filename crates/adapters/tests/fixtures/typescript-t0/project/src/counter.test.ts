import { describe, expect, it, test } from 'vitest'
import { increment, value } from './counter'

describe('counter', () => {
  it('incrementa de 0 a 1', () => {
    increment()
    expect(value()).toBe(1)
  })
  test.skip('omitido', () => {})
  test.todo('pendiente')
})
