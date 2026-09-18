import { describe, expect, it } from 'vitest'
import { areaPath, linePath, linearScale } from '../src/chart/geometry'

describe('chart geometry', () => {
  it('creates deterministic line and closed area paths', () => {
    expect(linePath([{ x: 1, y: 2 }, { x: 3, y: 4 }])).toBe('M1.00,2.00 L3.00,4.00')
    expect(areaPath([{ x: 1, y: 1 }, { x: 2, y: 2 }], [{ x: 1, y: 3 }, { x: 2, y: 4 }]))
      .toBe('M1.00,1.00 L2.00,2.00 L2.00,4.00 L1.00,3.00 Z')
  })

  it('maps a stable numeric domain to a range', () => {
    const scale = linearScale(0, 10, 100, 200)
    expect(scale(0)).toBe(100)
    expect(scale(5)).toBe(150)
    expect(scale(10)).toBe(200)
  })
})
