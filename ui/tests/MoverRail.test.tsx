import { render, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { MoverRail } from '../src/components/MoverRail'
import type { MoverView } from '../src/domain/view'

function mover(symbol: string, direction: 'UP' | 'DOWN', rank: number, changePercent: number): MoverView {
  return {
    symbol,
    direction,
    rank,
    previousRank: rank,
    price: 100,
    changePercent,
    modelUpProbability: null,
    freshnessMs: 20,
    sparkline: [8, 10],
  }
}

describe('MoverRail', () => {
  it('renders independent top-up and top-down rankings', () => {
    render(
      <MoverRail
        movers={[
          mover('AMD', 'UP', 1, 4.2),
          mover('NVDA', 'UP', 2, 3.1),
          mover('TSLA', 'DOWN', 1, -3.8),
        ]}
        selected="AMD"
        onSelect={() => undefined}
      />,
    )

    expect(screen.getByText('Top 10 Gainers')).toBeInTheDocument()
    expect(screen.getByText('Top 10 Decliners')).toBeInTheDocument()
    expect(screen.getByText('AMD')).toBeInTheDocument()
    expect(screen.getByText('TSLA')).toBeInTheDocument()
    expect(screen.getAllByText('#1')).toHaveLength(2)
  })

  it('never renders more than ten symbols per direction', () => {
    const movers = Array.from({ length: 14 }, (_, index) =>
      mover(`UP${index + 1}`, 'UP', index + 1, 14 - index),
    ).concat(
      Array.from({ length: 13 }, (_, index) =>
        mover(`DOWN${index + 1}`, 'DOWN', index + 1, -(14 - index)),
      ),
    )

    render(<MoverRail movers={movers} selected="UP1" onSelect={() => undefined} />)

    expect(screen.getAllByRole('button')).toHaveLength(20)
    expect(screen.getByText('UP10')).toBeInTheDocument()
    expect(screen.queryByText('UP11')).not.toBeInTheDocument()
    expect(screen.getByText('DOWN10')).toBeInTheDocument()
    expect(screen.queryByText('DOWN11')).not.toBeInTheDocument()
  })
})
