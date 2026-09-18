import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import type {
  PositionView,
  PredictiveTradeView,
  ResearchDailySummaryView,
  ResearchTradeView,
} from '../domain/view'

const dollarsFromMicros = (value: number | null) => {
  if (value === null) return '—'
  const dollars = value / 1_000_000
  const sign = dollars < 0 ? '−' : dollars > 0 ? '+' : ''
  return `${sign}$${Math.abs(dollars).toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`
}

const money = (value: number | null) => value === null ? '—' : `${value < 0 ? '−' : value > 0 ? '+' : ''}$${Math.abs(value).toFixed(2)}`
const percent = (value: number | null) => value === null ? '—' : `${(value * 100).toFixed(1)}%`
const label = (value: string) => value.replaceAll('_', ' ')
const dateLabel = (value: string) => new Date(`${value}T12:00:00`).toLocaleDateString([], {
  weekday: 'long', month: 'long', day: 'numeric', year: 'numeric',
})
const timestamp = (value: string | null) => value === null ? '—' : new Date(value).toLocaleString([], {
  month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit',
})
const timeOnly = (value: string) => new Date(value).toLocaleTimeString([], {
  hour: '2-digit', minute: '2-digit', second: '2-digit',
})
const duration = (seconds: number | null) => {
  if (seconds === null) return 'Open'
  if (seconds < 60) return `${seconds}s`
  const minutes = Math.floor(seconds / 60)
  const remainder = seconds % 60
  return remainder === 0 ? `${minutes}m` : `${minutes}m ${remainder}s`
}
const tone = (value: number | null) => value === null ? '' : value > 0 ? 'positive' : value < 0 ? 'negative' : ''

export function DailyPnlLauncher({ view }: { view: PredictiveTradeView }) {
  const report = view.research
  const trades = report?.trades ?? []
  const summaries = report?.daily_summaries ?? []
  const dates = [...new Set([...summaries.map((summary) => summary.trading_date), ...trades.map((trade) => trade.trading_date)])].sort().reverse()
  const [open, setOpen] = useState(false)
  const [requestedDate, setRequestedDate] = useState<string | null>(null)
  const selectedDate = requestedDate && dates.includes(requestedDate) ? requestedDate : dates[0] ?? null
  const selectedSummary = summaries.find((summary) => summary.trading_date === selectedDate)
  const selectedTrades = trades.filter((trade) => trade.trading_date === selectedDate)
  const positionsByCandidate = new Map(view.positions.map((position) => [position.candidateId, position]))
  const selectedOpenPositions = selectedTrades
    .filter((trade) => trade.status !== 'CLOSED')
    .map((trade) => positionsByCandidate.get(trade.candidate_id))
  const openMtmComplete = selectedOpenPositions.every((position) => position?.unrealizedPnl !== null && position?.unrealizedPnl !== undefined)
  const openMtm = openMtmComplete
    ? selectedOpenPositions.reduce((sum, position) => sum + (position?.unrealizedPnl ?? 0), 0)
    : null
  const netPnl = selectedSummary && openMtm !== null
    ? selectedSummary.realized_pnl_micros / 1_000_000 + openMtm
    : null
  const buttonRef = useRef<HTMLButtonElement>(null)

  useEffect(() => {
    if (!open) return
    const previousOverflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false)
    }
    document.addEventListener('keydown', closeOnEscape)
    return () => {
      document.body.style.overflow = previousOverflow
      document.removeEventListener('keydown', closeOnEscape)
    }
  }, [open])

  const close = () => {
    setOpen(false)
    window.setTimeout(() => buttonRef.current?.focus(), 0)
  }

  return (
    <>
      <button ref={buttonRef} type="button" className="daily-pnl-launcher" onClick={() => setOpen(true)}>
        <span><b>Daily P&amp;L</b><small>{selectedDate ? dateLabel(selectedDate) : 'No trade date published'}</small></span>
        <strong className={tone(netPnl)}>{netPnl === null ? 'View' : money(netPnl)}</strong>
        <em>{selectedTrades.length} {selectedTrades.length === 1 ? 'trade' : 'trades'}</em>
      </button>
      {open && createPortal(
        <div className="daily-pnl-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget) close() }}>
          <section className="daily-pnl-dialog" role="dialog" aria-modal="true" aria-labelledby="daily-pnl-title">
            <header className="daily-pnl-header">
              <div>
                <p className="eyebrow">Authoritative SIM trade ledger</p>
                <h2 id="daily-pnl-title">Daily P&amp;L</h2>
                <p>Realized results and current open marks remain separate and traceable.</p>
              </div>
              <div className="daily-pnl-header-actions">
                {dates.length > 0 && (
                  <label>
                    <span>Trading date</span>
                    <select aria-label="Daily P&L trading date" value={selectedDate ?? ''} onChange={(event) => setRequestedDate(event.target.value)}>
                      {dates.map((date) => <option key={date} value={date}>{dateLabel(date)}</option>)}
                    </select>
                  </label>
                )}
                <button type="button" className="daily-pnl-close" onClick={close} autoFocus aria-label="Close daily P&L">×</button>
              </div>
            </header>
            {selectedDate && selectedSummary ? (
              <>
                <DailySummary summary={selectedSummary} openMtm={openMtm} netPnl={netPnl} />
                <div className="daily-pnl-trades" aria-label={`Trades for ${selectedDate}`}>
                  <div className="daily-trade-sheet" role="table" aria-label={`Trade blotter for ${selectedDate}`}>
                    <div className="daily-trade-sheet-head" role="row">
                      <span role="columnheader">#</span>
                      <span role="columnheader">Symbol / structure</span>
                      <span role="columnheader">Opened</span>
                      <span role="columnheader">Status</span>
                      <span role="columnheader" className="numeric">Entry</span>
                      <span role="columnheader" className="numeric">Mark / exit</span>
                      <span role="columnheader" className="numeric">P&amp;L</span>
                      <span role="columnheader" className="numeric">R / risk</span>
                      <span role="columnheader" className="numeric">Entry POP</span>
                      <span role="columnheader" className="numeric">Now POP</span>
                      <span role="columnheader" className="numeric">Held</span>
                      <span role="columnheader" aria-label="Expand trade" />
                    </div>
                    {selectedTrades.map((trade, index) => (
                      <DailyTrade
                        key={trade.trade_id}
                        trade={trade}
                        position={positionsByCandidate.get(trade.candidate_id)}
                        index={index + 1}
                      />
                    ))}
                  </div>
                </div>
              </>
            ) : (
              <div className="daily-pnl-empty">
                <strong>No authoritative daily trade ledger published</strong>
                <span>Filled SIM trades will appear here after the session engine publishes their causal records.</span>
              </div>
            )}
            <footer className="daily-pnl-footer">
              <span>READ ONLY · NO BROKER WRITE</span>
              <small>The browser displays and aggregates published evidence; unavailable economics remain unavailable.</small>
            </footer>
          </section>
        </div>,
        document.body,
      )}
    </>
  )
}

function DailySummary({ summary, openMtm, netPnl }: {
  summary: ResearchDailySummaryView
  openMtm: number | null
  netPnl: number | null
}) {
  return (
    <section className="daily-pnl-summary" aria-label="Daily P&L summary">
      <SummaryMetric label="Net session P&L" value={money(netPnl)} tone={tone(netPnl)} detail="realized + published open MTM" featured />
      <SummaryMetric label="Realized P&L" value={dollarsFromMicros(summary.realized_pnl_micros)} tone={tone(summary.realized_pnl_micros)} detail={`${summary.completed_trades} completed`} />
      <SummaryMetric label="Open MTM" value={money(openMtm)} tone={tone(openMtm)} detail={`${summary.open_trades} open`} />
      <SummaryMetric label="Win rate" value={percent(summary.win_rate)} detail={`${summary.wins} wins · ${summary.losses} losses`} />
      <SummaryMetric label="Expectancy" value={dollarsFromMicros(summary.expectancy_micros)} tone={tone(summary.expectancy_micros)} detail="per completed trade" />
      <SummaryMetric label="Max drawdown" value={dollarsFromMicros(-summary.maximum_drawdown_micros)} tone="negative" detail="realized sequence" />
      <SummaryMetric label="Fees" value={dollarsFromMicros(-summary.total_fees_micros)} tone="negative" detail={`${summary.filled_trades} filled`} />
    </section>
  )
}

function SummaryMetric({ label: name, value, detail, tone: metricTone = '', featured = false }: {
  label: string
  value: string
  detail: string
  tone?: string
  featured?: boolean
}) {
  return <div className={`daily-pnl-summary-metric ${metricTone} ${featured ? 'featured' : ''}`}><span>{name}</span><strong>{value}</strong><small>{detail}</small></div>
}

function DailyTrade({ trade, position, index }: { trade: ResearchTradeView; position?: PositionView; index: number }) {
  const displayedPnl = trade.pnl_micros === null ? position?.unrealizedPnl ?? null : trade.pnl_micros / 1_000_000
  const displayedReturn = trade.return_on_defined_risk ?? position?.returnOnRisk ?? null
  const currentPop = trade.exit_probability_profit ?? position?.currentProbabilityProfit ?? null
  const markOrExit = trade.status === 'CLOSED'
    ? dollarsFromMicros(trade.exit_cash_flow_micros)
    : money(position?.markValue ?? null)
  const status = trade.status === 'CLOSED' ? trade.result : trade.status.replaceAll('_', ' ')
  return (
    <details className={`daily-trade-sheet-row ${tone(displayedPnl)}`}>
      <summary className="daily-trade-sheet-summary" aria-label={`Trade ${index}, ${trade.symbol}, ${status}`}>
        <span className="daily-trade-index" role="cell">{index}</span>
        <span className="daily-trade-symbol" role="cell">
          <strong>{trade.symbol}</strong>
          <small>{label(trade.structure)}</small>
        </span>
        <span role="cell" className="daily-trade-time">{timeOnly(trade.opened_at)}</span>
        <span role="cell"><span className={`trade-result result-${trade.result.toLowerCase()}`}>{status}</span></span>
        <span role="cell" className="numeric">{dollarsFromMicros(trade.entry_cash_flow_micros)}</span>
        <span role="cell" className="numeric">{markOrExit}</span>
        <strong role="cell" className={`numeric daily-trade-sheet-pnl ${tone(displayedPnl)}`}>{money(displayedPnl)}</strong>
        <span role="cell" className={`numeric ${tone(displayedReturn)}`}>{percent(displayedReturn)}</span>
        <span role="cell" className="numeric">{percent(trade.entry_probability_profit)}</span>
        <span role="cell" className="numeric">{percent(currentPop)}</span>
        <span role="cell" className="numeric">{duration(trade.duration_seconds)}</span>
        <span role="cell" className="daily-trade-expand" aria-hidden="true">›</span>
      </summary>
      <div className="daily-trade-sheet-detail">
        <div className="daily-trade-legs">
          <span className="daily-trade-section-label">Atomic legs · Qty {trade.quantity}</span>
          {trade.legs.map((leg) => (
            <div key={leg.contract_id} className={`daily-trade-leg ${leg.action.toLowerCase()}`}>
              <b>{leg.action}</b>
              <strong>{(leg.strike_micros / 1_000_000).toFixed(2)} {leg.side}</strong>
              <span>×{leg.quantity}</span>
              <code>{leg.contract_id}</code>
            </div>
          ))}
        </div>
        <dl className="daily-trade-metrics">
          <Detail label="Opened" value={timestamp(trade.opened_at)} />
          <Detail label="Closed" value={timestamp(trade.closed_at)} />
          <Detail label="Maximum risk" value={dollarsFromMicros(-trade.maximum_loss_micros)} />
          <Detail label="Fees" value={dollarsFromMicros(trade.fees_micros === null ? null : -trade.fees_micros)} />
          <Detail label="Exit trigger" value={trade.exit_trigger ? label(trade.exit_trigger) : '—'} />
          <Detail label="Manager" value={position ? label(position.managerAction) : '—'} />
          <Detail label="Mark age" value={position?.freshnessMs === null || position?.freshnessMs === undefined ? '—' : `${position.freshnessMs}ms`} />
          <Detail label="Lifecycle" value={trade.status === 'CLOSED' ? `${duration(trade.duration_seconds)} · ${status}` : 'OPEN'} />
        </dl>
        <div className="daily-trade-lineage">
          <span>Audit lineage</span>
          <code>trade {trade.trade_id}</code>
          <code>prediction {trade.prediction_id}</code>
          <code>candidate {trade.candidate_id}</code>
          <code>policy {trade.policy_version}</code>
        </div>
      </div>
    </details>
  )
}

function Detail({ label: name, value }: { label: string; value: string }) {
  return <div><dt>{name}</dt><dd>{value}</dd></div>
}
