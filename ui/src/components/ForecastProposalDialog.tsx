import { useEffect, useMemo, useState } from 'react'
import { createPortal } from 'react-dom'
import type { PredictiveTradeView, StrategyOpportunityView } from '../domain/view'

const money = (value: number | null | undefined) => value == null ? '—' : `${value < 0 ? '−' : ''}$${Math.abs(value).toFixed(0)}`
const percent = (value: number | null | undefined) => value == null ? '—' : `${(value * 100).toFixed(1)}%`

export function ForecastProposalDialog({
  symbol,
  view,
  status,
  onClose,
}: {
  symbol: string
  view: PredictiveTradeView
  status: string | null
  onClose: () => void
}) {
  const published = view.symbol === symbol
  const accepted = published && (view.forecastAcceptance?.disposition.startsWith('ACCEPTED_') ?? false)
  const opportunities = useMemo(() => {
    if (!accepted) return []
    const advised = view.structureAdvice?.advisedKind
    const rows = [...(view.strategyOpportunities ?? [])]
    rows.sort((left, right) => {
      const leftMatch = advised && left.kind === advised ? 0 : 1
      const rightMatch = advised && right.kind === advised ? 0 : 1
      if (leftMatch !== rightMatch) return leftMatch - rightMatch
      return right.rankingScore - left.rankingScore
    })
    return rows
  }, [accepted, view.strategyOpportunities, view.structureAdvice?.advisedKind])
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const selected = opportunities.find((item) => item.candidateId === selectedId) ?? opportunities[0] ?? null
  const [reason, setReason] = useState('')
  const [sending, setSending] = useState(false)
  const [commandState, setCommandState] = useState('')
  const control = view.controlPlane
  const commandEnabled = published
    && control?.operator.authority === 'AUDITED_SIM_OPERATIONS'
    && control.operator.endpoint !== null
  const canSubmit = commandEnabled && (control?.operator.supportedCommands.includes('SUBMIT_SIM_CANDIDATE') ?? false)
  const alreadyOpen = published && view.positions.some((position) => position.source === 'SIM' && position.symbol === symbol && position.status !== 'CLOSED')
  const pending = published && (control?.pendingOrders.some((order) => order.symbol === symbol) ?? false)

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose()
    }
    document.addEventListener('keydown', onKey)
    const previous = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    return () => {
      document.removeEventListener('keydown', onKey)
      document.body.style.overflow = previous
    }
  }, [onClose])

  const approve = async () => {
    if (!control?.operator.endpoint || !selected || reason.trim().length < 4 || sending || !canSubmit) return
    setSending(true)
    setCommandState('Queuing audited SIM submit…')
    try {
      const response = await fetch(control.operator.endpoint, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          runId: control.runId,
          command: 'SUBMIT_SIM_CANDIDATE',
          targetId: selected.candidateId,
          reason: reason.trim(),
          payload: { symbol },
        }),
      })
      const body = await response.text()
      if (!response.ok) throw new Error(body || `HTTP ${response.status}`)
      setCommandState('Command queued. The engine will publish its audited result shortly.')
      setReason('')
    } catch (error) {
      setCommandState(error instanceof Error ? error.message : 'Command failed')
    } finally {
      setSending(false)
    }
  }

  const horizon = view.tastycast?.horizons.find((item) => item.horizonSeconds === (view.horizonMinutes ?? 5) * 60)
    ?? view.tastycast?.horizons[0]
  const terminal = horizon?.path.at(-1) ?? view.forecast.at(-1)
  const failReason = !published
    ? (status ?? `Loading published forecast for ${symbol}…`)
    : null

  return createPortal(
    <div
      className="forecast-proposal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose()
      }}
    >
      <section className="forecast-proposal-dialog panel" role="dialog" aria-modal="true" aria-labelledby="forecast-proposal-title">
        <header>
          <div>
            <p className="eyebrow">Published forecast proposal · SIM only</p>
            <h2 id="forecast-proposal-title">{symbol}</h2>
            <p>Percentages are engine-published. The browser does not estimate missing economics.</p>
          </div>
          <button type="button" className="forecast-proposal-close" onClick={onClose} aria-label="Close forecast proposal">×</button>
        </header>
        {failReason && view.symbol !== symbol ? (
          <div className="unavailable-state">
            <strong>{status?.includes('No published') ? `No published forecast for ${symbol}` : failReason}</strong>
            <span>Forecast cannot invent a TastyCast. The name must already have a session view.</span>
          </div>
        ) : (
          <div className="forecast-proposal-body">
            <article>
              <h3>Forecast</h3>
              <dl>
                <ProposalRow label="P↑" value={percent(horizon?.probabilityUp ?? view.modelUpProbability)} />
                <ProposalRow label="Agreement" value={percent(horizon?.directionAgreement ?? view.confidence)} />
                <ProposalRow label="Quality" value={view.tastycast?.quality ?? '—'} />
                <ProposalRow label="P50" value={terminal ? `$${terminal.p50.toFixed(2)}` : '—'} />
                <ProposalRow label="80% range" value={terminal ? `$${terminal.p10.toFixed(2)}–$${terminal.p90.toFixed(2)}` : '—'} />
                <ProposalRow label="Regime" value={view.tastycast?.regime.replaceAll('_', ' ') ?? '—'} />
                <ProposalRow label="Acceptance" value={view.forecastAcceptance?.disposition.replaceAll('_', ' ') ?? 'UNAVAILABLE'} />
                <ProposalRow label="Advised" value={view.structureAdvice?.advisedKind.replaceAll('_', ' ') ?? '—'} />
              </dl>
              <small>{view.tastycast?.qualityReason ?? view.forecastAcceptance?.reasonCodes[0]?.replaceAll('_', ' ') ?? view.availability.prediction}</small>
            </article>
            <article>
              <h3>Trade suggestions</h3>
              {opportunities.length === 0 ? (
                <div className="unavailable-state">
                  <strong>{view.forecastAcceptance?.disposition === 'ABSTAIN'
                    ? 'Forecast abstained · no expressions'
                    : 'No published strategy opportunities'}</strong>
                  <span>Approve stays closed until the session publishes an accepted forecast and evaluated structures.</span>
                </div>
              ) : (
                <ul className="forecast-proposal-suggestions">
                  {opportunities.map((item) => (
                    <li key={item.candidateId}>
                      <label className={selected?.candidateId === item.candidateId ? 'selected' : ''}>
                        <input
                          type="radio"
                          name="forecast-proposal-candidate"
                          checked={selected?.candidateId === item.candidateId}
                          onChange={() => setSelectedId(item.candidateId)}
                        />
                        <SuggestionCard opportunity={item} advised={view.structureAdvice?.advisedKind} />
                      </label>
                    </li>
                  ))}
                </ul>
              )}
            </article>
          </div>
        )}
        <footer>
          <label>
            Audit reason
            <input
              value={reason}
              onChange={(event) => setReason(event.target.value)}
              maxLength={500}
              placeholder="Required to approve a SIM trade"
              disabled={!canSubmit || sending || !selected || alreadyOpen || pending}
            />
          </label>
          <div className="forecast-proposal-actions">
            <button type="button" onClick={onClose}>Dismiss</button>
            <button
              type="button"
              className="forecast-proposal-approve"
              onClick={() => void approve()}
              disabled={!canSubmit || sending || !selected || reason.trim().length < 4 || alreadyOpen || pending}
            >
              Approve SIM
            </button>
          </div>
          <span>
            {commandState
              || (alreadyOpen || pending
                ? `${symbol} already has a SIM order or open position`
                : canSubmit
                  ? 'Approve submits this published candidate. Broker write stays NONE. Auto-selector is unchanged.'
                  : commandEnabled
                    ? 'SIM submit is not attached on this producer.'
                    : 'Read-only · audited command service is not attached.')}
          </span>
        </footer>
      </section>
    </div>,
    document.body,
  )
}

function SuggestionCard({ opportunity, advised }: { opportunity: StrategyOpportunityView; advised?: string }) {
  const pop = opportunity.calibratedProbabilityProfit ?? opportunity.modeledProbabilityProfit
  return (
    <div>
      <strong>{opportunity.kind.replaceAll('_', ' ')}</strong>
      <small>
        {opportunity.legs.map((leg) => `${leg.action === 'BUY' ? '+' : '−'}${leg.strike.toFixed(1)}${leg.side[0]}`).join(' / ')}
        {' · '}
        {opportunity.expiration}
        {advised && opportunity.kind === advised ? ' · ADVISED' : opportunity.forecastFit ? ` · ${opportunity.forecastFit}` : ''}
      </small>
      <dl>
        <ProposalRow label="POP" value={percent(pop)} />
        <ProposalRow label="P(target)" value={percent(opportunity.probabilityTarget)} />
        <ProposalRow label="P(stop)" value={percent(opportunity.probabilityStop)} />
        <ProposalRow label="EV / risk" value={percent(opportunity.expectedReturnOnRisk)} />
        <ProposalRow label="Max risk" value={money(opportunity.maxLoss)} />
      </dl>
    </div>
  )
}

function ProposalRow({ label, value }: { label: string; value: string }) {
  return <div><dt>{label}</dt><dd>{value}</dd></div>
}
