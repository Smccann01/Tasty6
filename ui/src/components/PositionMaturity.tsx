import type { PositionView, PredictiveTradeView } from '../domain/view'

const percent = (value: number) => `${(value * 100).toFixed(1)}%`
const money = (value: number) => `${value < 0 ? '−' : value > 0 ? '+' : ''}$${Math.abs(value).toFixed(2)}`

export function PositionMaturity({ view, position }: { view: PredictiveTradeView; position: PositionView }) {
  const asOf = timestamp(position.decisionAt) ?? timestamp(view.decisionTimestamp)
  const openedAt = timestamp(position.openedAt)
  const scratchReview = timestamp(position.exitDeadline)
  const hardDeadline = timestamp(position.hardExitDeadline)
  const deadline = hardDeadline ?? scratchReview
  const elapsed = openedAt !== null && asOf !== null ? Math.max(0, asOf - openedAt) : null
  const remaining = deadline !== null && asOf !== null ? deadline - asOf : null
  const duration = openedAt !== null && deadline !== null ? deadline - openedAt : null
  const timeProgress = elapsed !== null && duration !== null && duration > 0
    ? Math.min(1, Math.max(0, elapsed / duration))
    : null
  const directionalEdge = position.probabilityTargetBeforeStop != null && position.probabilityStopBeforeTarget != null
    ? position.probabilityTargetBeforeStop - position.probabilityStopBeforeTarget
    : null
  const pnlClass = position.unrealizedPnl == null ? '' : position.unrealizedPnl >= 0 ? 'positive' : 'negative'

  return (
    <section className="position-maturity" aria-label="Selected open trade maturity">
      <div className="maturity-identity">
        <span className={`position-source source-${position.source.toLowerCase()}`}>{position.source}</span>
        <div>
          <strong>{position.structure}</strong>
          <small>Opened {formatClock(position.openedAt)} · {formatDuration(elapsed)} elapsed</small>
        </div>
        <span className={`manager-action manager-${position.managerAction.toLowerCase().replace('_', '-')}`}>
          {position.managerAction.replaceAll('_', ' ')}
        </span>
      </div>

      <div className="maturity-metrics">
        <MaturityMetric label="Open P&L" value={position.unrealizedPnl == null ? '—' : money(position.unrealizedPnl)} detail={position.returnOnRisk == null ? 'return unavailable' : `${percent(position.returnOnRisk)} of max risk`} className={pnlClass} />
        <MaturityMetric label="Target before stop" value={position.probabilityTargetBeforeStop == null ? '—' : percent(position.probabilityTargetBeforeStop)} detail={position.probabilityStopBeforeTarget == null ? 'stop probability unavailable' : `${percent(position.probabilityStopBeforeTarget)} stop first`} />
        <MaturityMetric label="Directional edge" value={directionalEdge == null ? '—' : percent(directionalEdge)} detail={position.probabilityAuthorityLevel?.replaceAll('_', ' ') ?? 'awaiting scenario evidence'} className={directionalEdge != null && directionalEdge > 0 ? 'positive' : directionalEdge != null ? 'negative' : ''} />
        <MaturityMetric
          label={hardDeadline == null ? 'Scratch review' : 'Hard-exit remaining'}
          value={remaining == null ? '—' : remaining <= 0 ? 'DUE' : formatDuration(remaining)}
          detail={hardDeadline == null
            ? (scratchReview == null ? 'no review time published' : `scratch review ${formatClock(position.exitDeadline!)} · hard ceiling unavailable from this producer`)
            : `hard exit ${formatClock(new Date(hardDeadline).toISOString())}${scratchReview == null ? '' : ` · scratch review ${scratchReview <= (asOf ?? scratchReview) ? 'due' : formatClock(position.exitDeadline!)}`}`}
        />
      </div>

      <div className="maturity-timeline">
        <div className="maturity-progress" aria-label={hardDeadline == null ? 'Position scratch-review progress' : 'Position hard-exit progress'}>
          <span style={{ width: `${(timeProgress ?? 0) * 100}%` }} />
        </div>
        <div className="probability-history">
          <div>
            <strong>Directional scenario state</strong>
            <small>{position.probabilityUpdatedAt ? `Updated ${formatClock(position.probabilityUpdatedAt)}` : 'Awaiting scenario re-evaluation'}</small>
          </div>
          <span className="probability-unavailable">Target first {position.probabilityTargetBeforeStop == null ? '—' : percent(position.probabilityTargetBeforeStop)} · stop first {position.probabilityStopBeforeTarget == null ? '—' : percent(position.probabilityStopBeforeTarget)}</span>
        </div>
      </div>
    </section>
  )
}

function MaturityMetric({ label, value, detail, className = '' }: { label: string; value: string; detail: string; className?: string }) {
  return <div><span>{label}</span><strong className={className}>{value}</strong><small>{detail}</small></div>
}

function timestamp(value: string | null | undefined): number | null {
  if (value === null || value === undefined) return null
  const result = Date.parse(value)
  return Number.isFinite(result) ? result : null
}

function formatClock(value: string): string {
  return new Date(value).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' })
}

function formatDuration(milliseconds: number | null): string {
  if (milliseconds === null) return '—'
  const totalSeconds = Math.max(0, Math.floor(milliseconds / 1_000))
  const hours = Math.floor(totalSeconds / 3_600)
  const minutes = Math.floor((totalSeconds % 3_600) / 60)
  const seconds = totalSeconds % 60
  if (hours > 0) return `${hours}h ${minutes}m`
  if (minutes > 0) return `${minutes}m ${seconds}s`
  return `${seconds}s`
}
