import type { ContractPairView, PredictiveTradeView } from '../domain/view'
import { AnimatedNumber } from './AnimatedNumber'

const percent = (value: number) => `${(value * 100).toFixed(1)}%`
const dollars = (value: number) => `${value >= 0 ? '+' : '−'}$${Math.abs(value).toFixed(2)}`

export function MetricCards({ view, pair }: { view: PredictiveTradeView; pair?: ContractPairView }) {
  const authority = {
    HYBRID_READ_ONLY: 'HYBRID',
    LIVE_HEALTHY: 'LIVE',
    REPLAY: 'REPLAY',
    STALE: 'STALE',
    UNAVAILABLE: 'UNAVAILABLE',
  }[view.provenance.dataState]
  if (view.modelUpProbability === null || view.confidence === null) {
    return (
      <section className="metric-grid" aria-label="Market metrics">
        <article className="metric-card panel"><span>Movers</span><strong>—</strong><small>{view.availability.movers}</small></article>
        <article className="metric-card panel"><span>Forecast</span><strong>—</strong><small>{view.availability.prediction}</small></article>
        <article className="metric-card panel"><span>Option EV</span><strong>—</strong><small>{view.availability.options}</small></article>
        <article className="metric-card panel"><span>Authority</span><strong>{authority}</strong><small>read-only</small></article>
      </section>
    )
  }
  if (!pair) {
    return (
      <section className="metric-grid" aria-label="Prediction metrics">
        <article className="metric-card panel"><span>Movers</span><strong>{view.movers.length}</strong><small>{view.availability.movers}</small></article>
        <article className="metric-card panel"><span>Model P↑</span><strong><AnimatedNumber value={view.modelUpProbability} format={percent} /></strong><small>{view.modelVersion}</small></article>
        <article className="metric-card panel"><span>Confidence</span><strong>{percent(view.confidence)}</strong><small>{view.calibrationVersion}</small></article>
        <article className="metric-card panel"><span>Authority</span><strong>{authority}</strong><small>unvalidated · read-only</small></article>
      </section>
    )
  }
  return (
    <section className="metric-grid" aria-label="Selected call and put pair metrics">
      <article className="metric-card panel"><span>Model P↑</span><strong><AnimatedNumber value={view.modelUpProbability} format={percent} /></strong><small>{view.modelVersion}</small></article>
      <article className="metric-card panel call-metric">
        <span>Modeled call POP · {view.horizonMinutes}m</span>
        <strong><AnimatedNumber value={pair.call.pProfitAtHorizonAfterCost} format={percent} /></strong>
        <div className="metric-evidence">
          <small>{pair.call.strike.toFixed(1)} C · EV {dollars(pair.call.expectedPnl)}</small>
          <small>P(target) {optionalPercent(pair.call.pTargetBeforeStopAfterCost)} · P(stop) not published</small>
          <small>Δ {pair.call.delta.toFixed(2)} · IV {percent(pair.call.impliedVolatility)}</small>
          <small>{pair.call.authorityLevel} · Q {pair.call.quoteAgeSeconds.toFixed(1)}s / G {pair.call.greeksAgeSeconds.toFixed(1)}s</small>
        </div>
      </article>
      <article className="metric-card panel put-metric">
        <span>Modeled put POP · {view.horizonMinutes}m</span>
        <strong><AnimatedNumber value={pair.put.pProfitAtHorizonAfterCost} format={percent} /></strong>
        <div className="metric-evidence">
          <small>{pair.put.strike.toFixed(1)} P · EV {dollars(pair.put.expectedPnl)}</small>
          <small>P(target) {optionalPercent(pair.put.pTargetBeforeStopAfterCost)} · P(stop) not published</small>
          <small>Δ {pair.put.delta.toFixed(2)} · IV {percent(pair.put.impliedVolatility)}</small>
          <small>{pair.put.authorityLevel} · Q {pair.put.quoteAgeSeconds.toFixed(1)}s / G {pair.put.greeksAgeSeconds.toFixed(1)}s</small>
        </div>
      </article>
      <article className="metric-card panel"><span>Selected comparison</span><strong className="pair-contracts">{pair.call.strike.toFixed(1)}C / {pair.put.strike.toFixed(1)}P</strong><small>independent alternatives · not a combined order</small></article>
      <article className="metric-card panel"><span>Confidence</span><strong>{percent(view.confidence)}</strong><small>{view.calibrationVersion}</small></article>
    </section>
  )
}

function optionalPercent(value: number | null): string {
  return value === null ? '—' : percent(value)
}
