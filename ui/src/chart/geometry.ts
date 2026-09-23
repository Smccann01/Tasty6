export interface ChartPoint {
  x: number
  y: number
}

export function linePath(points: ChartPoint[]): string {
  return points.map((point, index) => `${index === 0 ? 'M' : 'L'}${point.x.toFixed(2)},${point.y.toFixed(2)}`).join(' ')
}

export function areaPath(upper: ChartPoint[], lower: ChartPoint[]): string {
  if (upper.length === 0 || lower.length === 0) return ''
  const forward = linePath(upper)
  const reverse = [...lower]
    .reverse()
    .map((point) => `L${point.x.toFixed(2)},${point.y.toFixed(2)}`)
    .join(' ')
  return `${forward} ${reverse} Z`
}

export function linearScale(domainMin: number, domainMax: number, rangeMin: number, rangeMax: number) {
  const span = domainMax - domainMin || 1
  return (value: number) => rangeMin + ((value - domainMin) / span) * (rangeMax - rangeMin)
}

/** Keep first, last, and evenly spaced samples. A 1400px chart does not need thousands of path points. */
export function downsampleSeries<T>(points: T[], maxPoints: number): T[] {
  if (maxPoints < 2 || points.length <= maxPoints) return points
  const last = points.length - 1
  const sampled: T[] = []
  let previous = -1
  for (let index = 0; index < maxPoints; index += 1) {
    const source = index === maxPoints - 1 ? last : Math.round((index * last) / (maxPoints - 1))
    if (source === previous) continue
    const point = points[source]
    if (point !== undefined) sampled.push(point)
    previous = source
  }
  return sampled
}
