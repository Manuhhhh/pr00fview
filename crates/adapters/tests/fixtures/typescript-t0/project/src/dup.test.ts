import { expect, it } from 'vitest'
it('igual', () => { expect(1).toBe(2) })
it('igual', () => { expect(1).toBe(1) })
for (const n of [1, 2]) { it(`dinamico ${n}`, () => {}) }
