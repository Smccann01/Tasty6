import { useState } from 'react'
import type { ForecastAcceptanceView, ForecastCompatibilitySummaryView, ForecastStructureAdviceView, StrategyOpportunityView } from '../domain/view'

const families: Array<[StrategyOpportunityView['kind'], string]> = [
  ['LONG_CALL', 'Long call'],
  ['LONG_PUT', 'Long put'],
  ['BULL_CALL_DEBIT', 'Bull call debit'],
  ['BULL_PUT_CREDIT', 'Bull put credit'],
  ['BEAR_PUT_DEBIT', 'Bear put debit'],
  ['BEAR_CALL_CREDIT', 'Bear call credit'],
  ['CALL_CALENDAR_DEBIT', 'Call calendar'],
  ['PUT_CALENDAR_DEBIT', 'Put calendar'],
  ['IRON_CONDOR', 'Iron condor'],
  ['IRON_BUTTERFLY', 'Iron butterfly'],
  ['CALL_BUTTERFLY', 'Call butterfly'],
  ['PUT_BUTTERFLY', 'Put butterfly'],
] as const

const kindLabels: Record<StrategyOpportunityView['kind'], string> = {
  LONG_CALL: 'Long call',
  LONG_PUT: 'Long put',
  BULL_CALL_DEBIT: 'Bull call debit',
  BULL_PUT_CREDIT: 'Bull put credit',
  BEAR_PUT_DEBIT: 'Bear put debit',
  BEAR_CALL_CREDIT: 'Bear call credit',
  CALL_CALENDAR_DEBIT: 'Call calendar',
  PUT_CALENDAR_DEBIT: 'Put calendar',
  IRON_CONDOR: 'Iron condor',
  IRON_BUTTERFLY: 'Iron butterfly',
  CALL_BUTTERFLY: 'Call butterfly',
  PUT_BUTTERFLY: 'Put butterfly',
}

const money = (value: number) => `${value < 0 ? '−' : ''}$${Math.abs(value).toFixed(0)}`
const percent = (value: number) => `${(value * 100).toFixed(1)}%`
type StrategyLens = 'BALANCED' | 'DIRECTION' | 'EV' | 'RISK'

export function StrategyRibbon({
  opportunities,
  selectedStrategyKey,
  forecastAcceptance,
  forecastCompatibility,
  structureAdvice,
  onSelect,
}: {
  opportunities: StrategyOpportunityView[]
  selectedStrategyKey: string | null
  forecastAcceptance?: ForecastAcceptanceView
  forecastCompatibility?: ForecastCompatibilitySummaryView
  structureAdvice?: ForecastStructureAdviceView
  onSelect: (opportunity: StrategyOpportunityView) => void
}) {
  const [lens, setLens] = useState<StrategyLens>('BALANCED')
  const ranked = families.map(([kind, label]) => ({
    kind,
    label,
    opportunity: bestForLens(opportunities.filter((item) => item.kind === kind), lens),
  }))
  const scenarioSet = opportunities[0]?.scenarioSetId

  return (
    <section className="strategy-ribbon panel" aria-label="Strategy opportunities">
      <header className="strategy-ribbon-heading">
        <div>
          <p className="eyebrow">TastyCast → shared ScenarioSet → after-cost trade distributions</p>
          <h2>Forecast Expressions</h2>
        </div>
        <div className="strategy-heading-tools">
          <div className="strategy-lens" aria-label="Strategy ranking lens">
            {(['BALANCED', 'DIRECTION', 'EV', 'RISK'] as const).map((value) => (
              <button key={value} type="button" className={lens === value ? 'active' : ''} aria-pressed={lens === value} onClick={() => setLens(value)}>{value}</button>
            ))}
          </div>
          <div className="strategy-authority">
            <span>{opportunities.length > 0 ? `${opportunities.length} evaluated` : 'Awaiting option authority'}</span>
            <small>{scenarioSet ? `Scenario ${shortId(scenarioSet)}` : 'No profitability values inferred in browser'}</small>
            {forecastCompatibility && <small className="compatibility-summary">{forecastCompatibility.gateMode} FIT · {forecastCompatibility.shadowRejections} remote / {forecastCompatibility.observations} observed</small>}
            {structureAdvice && <small>Advised {structureAdvice.advisedKind.replaceAll('_', ' ')}</small>}
          </div>
        </div>
      </header>
      {opportunities.length === 0 ? (
        <div className="strategy-empty">
          <strong>{forecastAcceptance?.disposition === 'ABSTAIN' || structureAdvice?.advisedKind === 'NONE'
            ? 'Forecast abstained · expression search disabled'
            : 'No authoritative forecast expression yet'}</strong>
          <span>{structureAdvice?.advisedKind === 'NONE'
            ? `Forecast said none · ${(structureAdvice.reasonCodes[0] ?? 'expressions closed').replaceAll('_', ' ')}`
            : forecastAcceptance?.disposition === 'ABSTAIN'
              ? 'The forecast gate did not meet its causal quality threshold. No new strategy candidate was published.'
              : 'An accepted forecast plus fresh quotes, Greeks, and a frozen ScenarioSet are required before trade probabilities appear.'}</span>
        </div>
      ) : (
        <div className="strategy-matrix-wrap">
          <table className="strategy-matrix">
            <thead><tr><th>Strategy</th><th>Structure</th><th>Trade readiness</th><th>Forecast fit</th><th>Directional edge</th><th>EV</th><th>EV / Risk</th><th>Target / Stop</th><th>Max Risk</th><th>Liquidity</th><th>Fill Risk</th><th>Authority</th></tr></thead>
            <tbody>
              {ranked.map(({ kind, label, opportunity }) => opportunity ? (
                <tr key={kind} className={selectedStrategyKey === opportunity.strategyKey ? 'selected' : ''}>
                  <td>
                    <button
                      type="button"
                      aria-label={`Best ${label} · ${lensLabel(lens)}`}
                      aria-pressed={selectedStrategyKey === opportunity.strategyKey}
                      onClick={() => onSelect(opportunity)}
                    >
                      <span className="sr-only">Best {label} · {lensLabel(lens)}</span>
                      <span className={`strategy-direction ${opportunity.kind.includes('PUT') ? 'put' : 'call'}`}>{kindLabels[opportunity.kind]}</span>
                      <small>{opportunity.forecastFit === 'MATCH' || structureAdvice?.advisedKind === opportunity.kind ? 'Best for this forecast' : `Best by ${lensLabel(lens)}`}</small>
                    </button>
                  </td>
                  <td><strong>{legLabel(opportunity)}</strong><small>{opportunity.expiration}</small></td>
                  <td>{opportunity.tradeQualification
                    ? <><span className={`qualification-chip qualification-${opportunity.tradeQualification.disposition.toLowerCase().replace('_', '-')}`} title={opportunity.tradeQualification.reasonCodes.join(' · ')}>{qualificationLabel(opportunity.tradeQualification.disposition)} · {(opportunity.tradeQualification.overallScore * 100).toFixed(0)}</span>{opportunity.shadowHierarchicalScore && <small title="Forecast → barrier → economics → execution; shadow evidence only">Hierarchy {(opportunity.shadowHierarchicalScore.total * 100).toFixed(0)}</small>}{opportunity.simLearning && <small title={opportunity.simLearning.reasonCodes.join(' · ')}>Enhanced SIM: {opportunity.simLearning.enhancedLaneEligible ? 'allow' : opportunity.simLearning.disposition.replaceAll('_', ' ').toLowerCase()}</small>}</>
                    : '—'}</td>
                  <td>{opportunity.forecastCompatibility
                    ? <span className={`forecast-fit fit-${opportunity.forecastCompatibility.fit.toLowerCase()}`} title={opportunity.forecastCompatibility.reasonCodes.join(' · ')}>{opportunity.forecastCompatibility.fit} · {opportunity.forecastCompatibility.gateMode}</span>
                    : '—'}</td>
                  <td>{optionalPercent(opportunity.probabilityTarget !== null && opportunity.probabilityStop !== null ? opportunity.probabilityTarget - opportunity.probabilityStop : null)}</td>
                  <td className={opportunity.expectedPnl >= 0 ? 'positive' : 'negative'}>{money(opportunity.expectedPnl)}</td>
                  <td className={opportunity.expectedReturnOnRisk >= 0 ? 'positive' : 'negative'}>{percent(opportunity.expectedReturnOnRisk)}</td>
                  <td>{optionalPercent(opportunity.probabilityTarget)} / {optionalPercent(opportunity.probabilityStop)}</td>
                  <td>{money(opportunity.maxLoss)}</td>
                  <td>{opportunity.liquidityScore.toFixed(0)}</td>
                  <td>{fillRisk(opportunity.fillUncertainty)}</td>
                  <td><span className="strategy-authority-chip">{opportunity.authorityLevel}</span></td>
                </tr>
              ) : (
                <tr className="unavailable" key={kind}><td><span className="strategy-direction">{label}</span></td><td colSpan={11}>Current evidence did not produce this ranking.</td></tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  )
}

function qualificationLabel(value: NonNullable<StrategyOpportunityView['tradeQualification']>['disposition']): string {
  if (value === 'SHADOW_PASS') return 'Shadow pass'
  if (value === 'SHADOW_REJECT') return 'Shadow reject'
  return 'Needs evidence'
}

function bestForLens(opportunities: StrategyOpportunityView[], lens: StrategyLens): StrategyOpportunityView | undefined {
  const metric = (item: StrategyOpportunityView) => {
    if (lens === 'DIRECTION') return (item.probabilityTarget ?? 0) - (item.probabilityStop ?? 0)
    if (lens === 'EV') return item.expectedPnl
    if (lens === 'RISK') return item.expectedReturnOnRisk
    return item.rankingScore
  }
  return [...opportunities].sort((left, right) => metric(right) - metric(left) || left.strategyKey.localeCompare(right.strategyKey))[0]
}

function lensLabel(lens: StrategyLens): string {
  if (lens === 'DIRECTION') return 'directional edge'
  if (lens === 'EV') return 'expected value'
  if (lens === 'RISK') return 'risk efficiency'
  return 'balanced'
}

function optionalPercent(value: number | null): string {
  return value === null ? '—' : percent(value)
}

function fillRisk(value: number): string {
  if (value <= 15) return 'Low'
  if (value <= 35) return 'Medium'
  return 'High'
}

function legLabel(opportunity: StrategyOpportunityView): string {
  return opportunity.legs
    .map((leg) => `${leg.action === 'BUY' ? '+' : '−'}${leg.strike.toFixed(1)}${leg.side === 'CALL' ? 'C' : 'P'}`)
    .join(' / ')
}

function shortId(value: string): string {
  return value.length <= 18 ? value : `${value.slice(0, 8)}…${value.slice(-6)}`
}
