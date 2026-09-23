import { memo } from 'react'
import type { MoverView, PositionView } from '../domain/view'

interface MoverRailProps {
  movers: MoverView[]
  selected: string
  onSelect: (symbol: string) => void
  availability?: string
  positions?: PositionView[]
}

function MoverRailView({ movers, selected, onSelect, availability = 'AVAILABLE', positions = [] }: MoverRailProps) {
  const openPositions = positions
    .filter((position) => position.status !== 'CLOSED')
    .sort((left, right) => positionPriority(left) - positionPriority(right)
      || left.openedAt.localeCompare(right.openedAt))
  const positionsBySymbol = new Map<string, PositionView[]>()
  for (const position of openPositions) {
    const symbolPositions = positionsBySymbol.get(position.symbol) ?? []
    symbolPositions.push(position)
    positionsBySymbol.set(position.symbol, symbolPositions)
  }
  const gainers = movers
    .filter((mover) => mover.direction === 'UP' || (mover.direction === undefined && mover.changePercent > 0))
    .sort((left, right) => left.rank - right.rank)
    .slice(0, 10)
  const losers = movers
    .filter((mover) => mover.direction === 'DOWN' || (mover.direction === undefined && mover.changePercent < 0))
    .sort((left, right) => left.rank - right.rank)
    .slice(0, 10)
  const visibleCount = gainers.length + losers.length

  const cards = (items: MoverView[]) => items.map((mover) => {
    const positive = mover.changePercent >= 0
    const symbolPositions = positionsBySymbol.get(mover.symbol) ?? []
    const points = mover.sparkline.map((value, index) => `${(index / (mover.sparkline.length - 1)) * 76},${28 - value}`).join(' ')
    return (
      <button
        key={mover.symbol}
        type="button"
        className={`mover-card ${selected === mover.symbol ? 'selected' : ''}`}
        onClick={() => onSelect(mover.symbol)}
        aria-pressed={selected === mover.symbol}
        title={mover.symbol === selected ? 'Pinned authoritative projection' : `Open ${mover.symbol} authoritative projection`}
      >
        <span className="mover-rank">#{mover.rank}</span>
        <span className="mover-symbol">{mover.symbol}{symbolPositions.length > 0 && <small>OPEN {symbolPositions.length}</small>}</span>
        <span className={`mover-change ${positive ? 'positive' : 'negative'}`}>{positive ? '+' : ''}{mover.changePercent.toFixed(2)}%</span>
        <svg viewBox="0 0 76 32" aria-hidden="true"><polyline points={points} /></svg>
        <span className="mover-meta">{mover.modelUpProbability === null ? 'Forecast unavailable' : `P↑ ${Math.round(mover.modelUpProbability * 100)}%`} · {mover.freshnessMs}ms</span>
        <span className={`rank-shift ${mover.rank < mover.previousRank ? 'up' : mover.rank > mover.previousRank ? 'down' : ''}`}>
          {mover.rank < mover.previousRank ? '↑' : mover.rank > mover.previousRank ? '↓' : '—'}
        </span>
      </button>
    )
  })

  return (
    <aside className="mover-panel panel" aria-label="Top movers up and down">
      <div className="panel-heading">
        <div>
          <p className="eyebrow">Bounded discovery universe</p>
          <h2>Top Movers Up &amp; Down</h2>
        </div>
        <span className="count-chip">{visibleCount}</span>
      </div>
      {openPositions.length > 0 && (
        <div className="position-pins" aria-label="Open position tickers">
          <div className="mover-bucket positions"><span>Open positions</span><small>{openPositions.length}</small></div>
          {Array.from(positionsBySymbol, ([symbol, symbolPositions]) => {
            const pnl = symbolPositions.reduce((total, position) => total + (position.unrealizedPnl ?? 0), 0)
            const urgent = symbolPositions.some((position) => position.managerAction === 'EXIT_REQUIRED')
            const blocked = symbolPositions.some((position) => position.managerAction === 'MANAGEMENT_BLOCKED')
            return (
              <button
                key={symbol}
                type="button"
                className={`position-pin ${selected === symbol ? 'selected' : ''}`}
                onClick={() => onSelect(symbol)}
                aria-label={`Track open ${symbol} position`}
                aria-pressed={selected === symbol}
              >
                <span><strong>{symbol}</strong><small>{symbolPositions.length > 1 ? `${symbolPositions.length} trades` : symbolPositions[0].structure.replaceAll('_', ' ')}</small></span>
                <span className={pnl >= 0 ? 'positive' : 'negative'}>{formatPnl(pnl)}</span>
                <em className={urgent ? 'exit' : blocked ? 'blocked' : ''}>{urgent ? 'EXIT' : blocked ? 'BLOCKED' : 'TRACK'}</em>
              </button>
            )
          })}
        </div>
      )}
      <div className="mover-list">
        {visibleCount === 0 && (
          <div className="unavailable-state">
            <strong>{availability === 'AVAILABLE' ? 'No eligible movers' : 'Mover stream unavailable'}</strong>
            <span>{availability === 'AVAILABLE' ? 'No symbols currently meet the ranked mover criteria' : 'Awaiting Build 3'}</span>
          </div>
        )}
        {visibleCount > 0 && <div className="mover-bucket up"><span>Top 10 Gainers</span><small>{gainers.length}</small></div>}
        {cards(gainers)}
        {visibleCount > 0 && gainers.length === 0 && <div className="mover-bucket-empty">No fresh advancers</div>}
        {visibleCount > 0 && <div className="mover-bucket down"><span>Top 10 Decliners</span><small>{losers.length}</small></div>}
        {cards(losers)}
        {visibleCount > 0 && losers.length === 0 && <div className="mover-bucket-empty">No fresh decliners</div>}
      </div>
    </aside>
  )
}

function sameMovers(left: MoverView[], right: MoverView[]): boolean {
  return left.length === right.length
    && left.every((mover, index) => {
      const other = right[index]
      return other !== undefined
        && mover.symbol === other.symbol
        && mover.rank === other.rank
        && mover.price === other.price
        && mover.changePercent === other.changePercent
        && mover.freshnessMs === other.freshnessMs
    })
}

export const MoverRail = memo(MoverRailView, (previous, next) => (
  previous.selected === next.selected
    && previous.availability === next.availability
    && previous.onSelect === next.onSelect
    && sameMovers(previous.movers, next.movers)
    && (previous.positions?.length ?? 0) === (next.positions?.length ?? 0)
))

function positionPriority(position: PositionView): number {
  if (position.managerAction === 'EXIT_REQUIRED') return 0
  if (position.managerAction === 'MANAGEMENT_BLOCKED') return 1
  return 2
}

function formatPnl(value: number): string {
  const sign = value > 0 ? '+' : value < 0 ? '−' : ''
  return `${sign}$${Math.abs(value).toFixed(0)}`
}
