import type { PositionView, PredictiveTradeView } from '../domain/view'

const percent = (value: number) => `${(value * 100).toFixed(1)}%`
const money = (value: number) => `${value < 0 ? '−' : value > 0 ? '+' : ''}$${Math.abs(value).toFixed(2)}`

export function PositionMaturity({ view, position }: { view: PredictiveTradeView; position: PositionView }) {
  const asOf = timestamp(position.decisionAt) ?? timestamp(view.decisionTimestamp)
  const openedAt = timestamp(position.openedAt)
  const deadline = timestamp(position.exitDeadline)
  const elapsed = openedAt !== null && asOf !== null ? Math.max(0, asOf - openedAt) : null
  const remaining = deadline !== null && asOf !== null ? deadline - asOf : null
  const duration = openedAt !== null && deadline !== null ? deadline - openedAt : null
  const timeProgress = elapsed !== null && duration !== null && duration > 0
    ? Math.min(1, Math.max(0, elapsed / duration))
    : null
  const probabilityPoints = maturityProbabilities(position)
  const probabilityPath = probabilitySparkline(probabilityPoints)
  const probabilityDelta = position.entryProbabilityProfit != null && position.currentProbabilityProfit != null
    ? position.currentProbabilityProfit - position.entryProbabilityProfit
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
        <MaturityMetric label="Modeled POP now" value={position.currentProbabilityProfit == null ? '—' : percent(position.currentProbabilityProfit)} detail={position.currentProbabilityProfit == null ? 'awaiting scenario re-evaluation' : `${position.probabilityAuthorityLevel?.replaceAll('_', ' ') ?? 'authority unavailable'}`} />
        <MaturityMetric label="Entry modeled POP" value={position.entryProbabilityProfit == null ? '—' : percent(position.entryProbabilityProfit)} detail={probabilityDelta == null ? 'entry evidence unavailable' : `${probabilityDelta >= 0 ? '+' : ''}${percent(probabilityDelta)} since entry`} />
        <MaturityMetric label="Target before stop" value={position.probabilityTargetBeforeStop == null ? '—' : percent(position.probabilityTargetBeforeStop)} detail={position.probabilityStopBeforeTarget == null ? 'stop probability unavailable' : `${percent(position.probabilityStopBeforeTarget)} stop first`} />
        <MaturityMetric label="Time remaining" value={remaining == null ? '—' : remaining <= 0 ? 'DUE' : formatDuration(remaining)} detail={position.exitDeadline == null ? 'no time stop published' : `time stop ${formatClock(position.exitDeadline)}`} />
      </div>

      <div className="maturity-timeline">
        <div className="maturity-progress" aria-label="Position time-stop progress">
          <span style={{ width: `${(timeProgress ?? 0) * 100}%` }} />
        </div>
        <div className="probability-history">
          <div>
            <strong>Modeled probability history</strong>
            <small>{probabilityPoints.length > 1 ? `${probabilityPoints.length} causal observations` : 'No probability history published'}</small>
          </div>
          {probabilityPath === null ? (
            <span className="probability-unavailable">Awaiting position ScenarioSet updates</span>
          ) : (
            <svg viewBox="0 0 260 54" role="img" aria-label="Modeled probability of profit as the selected position matures">
              <line x1="8" x2="252" y1="27" y2="27" />
              <path d={probabilityPath} />
              {probabilityPoints.map((point, index) => (
                <circle key={`${point.at}:${index}`} cx={probabilityX(point.at, probabilityPoints)} cy={probabilityY(point.value)} r={index === probabilityPoints.length - 1 ? 4 : 2.5} />
              ))}
              <text x="8" y="51">ENTRY</text>
              <text x="252" y="51" textAnchor="end">NOW</text>
            </svg>
          )}
        </div>
      </div>
    </section>
  )
}

function MaturityMetric({ label, value, detail, className = '' }: { label: string; value: string; detail: string; className?: string }) {
  return <div><span>{label}</span><strong className={className}>{value}</strong><small>{detail}</small></div>
}

interface ProbabilityPoint { at: number; value: number }

function maturityProbabilities(position: PositionView): ProbabilityPoint[] {
  const points = (position.markHistory ?? [])
    .filter((mark) => mark.probabilityProfit !== null)
    .map((mark) => ({ at: Date.parse(mark.at), value: mark.probabilityProfit as number }))
    .filter((point) => Number.isFinite(point.at))
  if (points.length > 0) return points
  const entryAt = timestamp(position.openedAt)
  const currentAt = timestamp(position.probabilityUpdatedAt) ?? timestamp(position.decisionAt)
  if (entryAt === null || position.entryProbabilityProfit == null) return []
  const fallback = [{ at: entryAt, value: position.entryProbabilityProfit }]
  if (currentAt !== null && position.currentProbabilityProfit != null && currentAt >= entryAt) {
    fallback.push({ at: currentAt, value: position.currentProbabilityProfit })
  }
  return fallback
}

function probabilitySparkline(points: ProbabilityPoint[]): string | null {
  if (points.length < 2) return null
  return points
    .map((point, index) => `${index === 0 ? 'M' : 'L'} ${probabilityX(point.at, points).toFixed(2)} ${probabilityY(point.value).toFixed(2)}`)
    .join(' ')
}

function probabilityX(at: number, points: ProbabilityPoint[]): number {
  const start = points[0]?.at ?? at
  const end = points.at(-1)?.at ?? at
  return end === start ? 130 : 8 + ((at - start) / (end - start)) * 244
}

function probabilityY(value: number): number {
  return 45 - Math.min(1, Math.max(0, value)) * 37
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
