import type { ContractPairView, ForecastStructureAdviceView, PositionView, PredictiveTradeView, StrategyOpportunityView } from '../domain/view'
import { DailyPnlLauncher } from './DailyPnlDialog'

const money = (value: number | null) => value === null ? '—' : `${value < 0 ? '−' : value > 0 ? '+' : ''}$${Math.abs(value).toFixed(2)}`
const percent = (value: number | null) => value === null ? '—' : `${(value * 100).toFixed(1)}%`

export function DecisionRail({
  view,
  pair,
  opportunity,
  position,
}: {
  view: PredictiveTradeView
  pair?: ContractPairView
  opportunity?: StrategyOpportunityView
  position?: PositionView
}) {
  return (
    <aside className="decision-rail" aria-label="Decision inspector">
      <ForecastDecision view={view} />
      {view.structureAdvice && <StructureAdviceCard advice={view.structureAdvice} />}
      {position
        ? <PositionDecision position={position} />
        : opportunity
          ? <StrategyDecision opportunity={opportunity} />
          : pair
            ? <PairDecision pair={pair} horizon={view.horizonMinutes} />
            : <UnavailableDecision view={view} />}
      <div className="decision-safety">
        <span>{view.liveControl.brokerWriteCapability === 'NONE' ? 'READ ONLY · NO BROKER WRITE' : 'CONFIRMED LIVE ONLY'}</span>
        <small>Values are published by the authoritative engine. The browser does not estimate missing economics.</small>
      </div>
      <DailyPnlLauncher view={view} />
    </aside>
  )
}

function ForecastDecision({ view }: { view: PredictiveTradeView }) {
  const horizon = view.tastycast?.horizons.find((item) => item.horizonSeconds === (view.horizonMinutes ?? 5) * 60)
    ?? view.tastycast?.horizons[0]
  const terminal = horizon?.path.at(-1) ?? view.forecast.at(-1)
  return (
    <section className="decision-card forecast-decision">
      <header><span>Forecast</span><i className={`quality-dot quality-${view.tastycast?.quality.toLowerCase() ?? 'unknown'}`} /></header>
      <div className="decision-primary"><strong>{percent(horizon?.probabilityUp ?? view.modelUpProbability)}</strong><span>P↑ · {horizon ? `${horizon.horizonSeconds / 60}m` : `${view.horizonMinutes ?? '—'}m`}</span></div>
      <dl>
        <Row label="P50" value={terminal ? `$${terminal.p50.toFixed(2)}` : '—'} />
        <Row label="80% range" value={terminal ? `$${terminal.p10.toFixed(2)}–$${terminal.p90.toFixed(2)}` : '—'} />
        <Row label="Regime" value={view.tastycast?.regime.replaceAll('_', ' ') ?? 'Baseline'} />
        <Row label="Agreement" value={percent(horizon?.directionAgreement ?? view.confidence)} />
      </dl>
      <small>{view.tastycast?.qualityReason ?? view.calibrationVersion ?? view.availability.prediction}</small>
    </section>
  )
}

function StrategyDecision({ opportunity }: { opportunity: StrategyOpportunityView }) {
  return (
    <section className="decision-card trade-decision">
      <header><span>Analyzed expression</span><b>{opportunity.kind.replaceAll('_', ' ')}</b></header>
      <h3>{opportunity.legs.map((leg) => `${leg.action === 'BUY' ? '+' : '−'}${leg.strike.toFixed(1)}${leg.side[0]}`).join(' / ')}</h3>
      <p>{opportunity.expiration} · {opportunity.authorityLevel.replaceAll('_', ' ')}</p>
      <div className="decision-metric-grid">
        <Metric label={opportunity.calibratedProbabilityProfit === null ? 'Modeled POP' : 'Calibrated POP'} value={percent(opportunity.calibratedProbabilityProfit ?? opportunity.modeledProbabilityProfit)} />
        <Metric label="Expected P&L" value={money(opportunity.expectedPnl)} positive={opportunity.expectedPnl > 0} />
        <Metric label="EV / risk" value={percent(opportunity.expectedReturnOnRisk)} positive={opportunity.expectedReturnOnRisk > 0} />
        <Metric label="Max risk" value={money(opportunity.maxLoss)} />
      </div>
      <dl>
        <Row label="Trade readiness" value={opportunity.tradeQualification
          ? `${opportunity.tradeQualification.disposition.replaceAll('_', ' ')} · ${(opportunity.tradeQualification.overallScore * 100).toFixed(0)}`
          : '—'} />
        <Row label="Net Δ / Γ" value={opportunity.tradeQualification?.greekExposure
          ? `${signed(opportunity.tradeQualification.greekExposure.netDelta, 3)} / ${signed(opportunity.tradeQualification.greekExposure.netGamma, 4)}`
          : '—'} />
        <Row label="Θ / day" value={opportunity.tradeQualification?.greekExposure
          ? signed(opportunity.tradeQualification.greekExposure.netThetaPerDay, 3)
          : '—'} />
        <Row label="Forecast Greek P&L" value={money(opportunity.tradeQualification?.greekExposure?.expectedDirectionalPnl ?? null)} />
        <Row label="Cost-stressed EV" value={money(opportunity.tradeQualification?.stressedExpectedPnl ?? null)} />
        <Row label="Forecast fit" value={opportunity.forecastCompatibility ? `${opportunity.forecastCompatibility.fit} · ${opportunity.forecastCompatibility.gateMode}` : '—'} />
        <Row label="BE touch" value={percent(opportunity.forecastCompatibility?.primaryBarrier?.probabilityTouch ?? null)} />
        <Row label="Target first" value={percent(opportunity.probabilityTarget)} />
        <Row label="Stop first" value={percent(opportunity.probabilityStop)} />
        <Row label="Expected shortfall" value={money(opportunity.expectedShortfall05)} />
        <Row label="Liquidity / fill" value={`${opportunity.liquidityScore.toFixed(0)} / ${opportunity.fillUncertainty.toFixed(0)}`} />
      </dl>
      {opportunity.tradeQualification && <div className="qualification-checks">
        {opportunity.tradeQualification.checks.map((check) => <span key={check.key} className={`qualification-check check-${check.status.toLowerCase()}`} title={check.summary}>{check.key.replaceAll('_', ' ')}</span>)}
      </div>}
      <span className="authority-chip">{opportunity.calibratedProbabilityProfit === null ? 'UNCALIBRATED' : opportunity.authorityLevel}</span>
    </section>
  )
}

function signed(value: number, digits: number): string {
  return `${value >= 0 ? '+' : ''}${value.toFixed(digits)}`
}

function PositionDecision({ position }: { position: PositionView }) {
  const delta = position.entryProbabilityProfit !== null && position.entryProbabilityProfit !== undefined
    && position.currentProbabilityProfit !== null && position.currentProbabilityProfit !== undefined
    ? position.currentProbabilityProfit - position.entryProbabilityProfit
    : null
  return (
    <section className={`decision-card position-decision manager-${position.managerAction.toLowerCase().replace('_', '-')}`}>
      <header><span>Open trade · {position.source}</span><b>{position.managerAction.replaceAll('_', ' ')}</b></header>
      <h3>{position.symbol} · {position.structure}</h3>
      <div className="decision-metric-grid">
        <Metric label="Open P&L" value={money(position.unrealizedPnl)} positive={(position.unrealizedPnl ?? 0) > 0} />
        <Metric label="Return / risk" value={percent(position.returnOnRisk)} positive={(position.returnOnRisk ?? 0) > 0} />
        <Metric label="Entry POP" value={percent(position.entryProbabilityProfit ?? null)} />
        <Metric label="Current POP" value={percent(position.currentProbabilityProfit ?? null)} />
      </div>
      <dl>
        <Row label="POP change" value={delta === null ? '—' : `${delta >= 0 ? '+' : ''}${(delta * 100).toFixed(1)} pts`} />
        <Row label="Target / stop" value={`${percent(position.probabilityTargetBeforeStop ?? null)} / ${percent(position.probabilityStopBeforeTarget ?? null)}`} />
        <Row label="Entry / mark" value={`${money(position.entryValue)} / ${money(position.markValue)}`} />
        <Row label="Mark age" value={position.freshnessMs === null ? '—' : `${position.freshnessMs}ms`} />
      </dl>
      {position.reasonCodes.length > 0 && <div className="reason-list">{position.reasonCodes.map((reason) => <span key={reason}>{reason.replaceAll('_', ' ')}</span>)}</div>}
    </section>
  )
}

function PairDecision({ pair, horizon }: { pair: ContractPairView; horizon: number | null }) {
  return (
    <section className="decision-card pair-decision">
      <header><span>Selected alternatives</span><b>{horizon ?? '—'}m</b></header>
      <h3>{pair.call.strike.toFixed(1)}C / {pair.put.strike.toFixed(1)}P</h3>
      <div className="decision-side call"><span>CALL</span><strong>{percent(pair.call.pProfitAtHorizonAfterCost)}</strong><small>EV {money(pair.call.expectedPnl)} · Δ {pair.call.delta.toFixed(2)}</small></div>
      <div className="decision-side put"><span>PUT</span><strong>{percent(pair.put.pProfitAtHorizonAfterCost)}</strong><small>EV {money(pair.put.expectedPnl)} · Δ {pair.put.delta.toFixed(2)}</small></div>
      <dl>
        <Row label="Call quote / Greeks" value={`${pair.call.quoteAgeSeconds.toFixed(1)}s / ${pair.call.greeksAgeSeconds.toFixed(1)}s`} />
        <Row label="Put quote / Greeks" value={`${pair.put.quoteAgeSeconds.toFixed(1)}s / ${pair.put.greeksAgeSeconds.toFixed(1)}s`} />
      </dl>
    </section>
  )
}

function StructureAdviceCard({ advice }: { advice: ForecastStructureAdviceView }) {
  const family = advice.advisedKind.replaceAll('_', ' ')
  const policyLabel = advice.policyVersion.includes('_V3_')
    ? 'V3'
    : advice.policyVersion.endsWith('_V2') ? 'V2' : 'V1'
  const gateLabel = advice.gate === 'EXPRESSIONS_CLOSED'
    ? 'CLOSED'
    : policyLabel === 'V3' ? 'STAGED' : 'ACCEPTED'
  return (
    <section className="decision-card structure-advice" aria-label="Forecast structure advice">
      <header>
        <span>Structure</span>
        <b>{policyLabel} {gateLabel}</b>
      </header>
      <h3>{family}</h3>
      <p>{advice.archetype.replaceAll('_', ' ')} · {advice.authority.replaceAll('_', ' ')}</p>
      <dl>
        <Row label="P↑ / edge" value={`${percent(advice.servedEvidence.probabilityUp)} / ${percent(advice.servedEvidence.directionEdge)}`} />
        <Row label="Touch up / down" value={`${percent(advice.servedEvidence.upsideTouch)} / ${percent(advice.servedEvidence.downsideTouch)}`} />
        <Row label="Alternate" value={advice.alternateKind ? advice.alternateKind.replaceAll('_', ' ') : '—'} />
        <Row label="Selector" value={advice.advisedKind === 'NONE' ? 'No SIM family' : 'Cycle MATCH then EV/POP/RoR'} />
      </dl>
      {advice.reasonCodes.length > 0 && (
        <div className="reason-list">{advice.reasonCodes.slice(0, 6).map((reason) => <span key={reason}>{reason.replaceAll('_', ' ')}</span>)}</div>
      )}
      {advice.v4Notes.length > 0 && (
        <div className="structure-v4-notes">
          <small>RESEARCH ONLY</small>
          {advice.v4Notes.map((note) => <p key={`${note.modelId}:${note.note}`}>{note.modelId} · {note.note}</p>)}
        </div>
      )}
    </section>
  )
}

function UnavailableDecision({ view }: { view: PredictiveTradeView }) {
  const advice = view.structureAdvice
  if (advice?.advisedKind === 'NONE') {
    return (
      <section className="decision-card unavailable-decision">
        <header><span>Trade expression</span></header>
        <strong>Forecast said none</strong>
        <p>{advice.reasonCodes[0]?.replaceAll('_', ' ') ?? view.availability.options}</p>
      </section>
    )
  }
  return <section className="decision-card unavailable-decision"><header><span>Trade expression</span></header><strong>Awaiting option authority</strong><p>{view.availability.options}</p></section>
}

function Row({ label, value }: { label: string; value: string }) {
  return <div><dt>{label}</dt><dd>{value}</dd></div>
}

function Metric({ label, value, positive = false }: { label: string; value: string; positive?: boolean }) {
  return <div><span>{label}</span><strong className={positive ? 'positive' : ''}>{value}</strong></div>
}
