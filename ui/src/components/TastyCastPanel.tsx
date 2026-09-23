import { memo } from 'react'
import type { TastyCastView } from '../domain/view'

const percent = (value: number) => `${(value * 100).toFixed(1)}%`
const price = (value: number) => `$${value.toFixed(2)}`
const horizonLabel = (seconds: number) => seconds < 60 ? `${seconds}s` : `${seconds / 60}m`
const label = (value: string) => value.replaceAll('_', ' ')

function TastyCastPanelView({ forecast }: { forecast?: TastyCastView }) {
  if (!forecast) {
    return (
      <section className="panel tastycast-panel unavailable" aria-label="TastyCast ensemble">
        <div><span className="eyebrow">Predictive ensemble sidecar</span><h2>TastyCast awaiting causal history</h2></div>
        <p>The market feed remains active. Ensemble evidence appears after the bounded lookback is complete.</p>
      </section>
    )
  }
  const unavailable = forecast.horizons[0]?.members.filter((member) => member.status === 'UNAVAILABLE') ?? []
  const strikeMap = [...(forecast.strikeMap ?? [])]
    .sort((left, right) => left.normalizedDistance - right.normalizedDistance)
  const visibleStrikes = [
    ...strikeMap.filter((item) => item.side === 'UPSIDE').slice(0, 4),
    ...strikeMap.filter((item) => item.side === 'DOWNSIDE').slice(0, 4),
  ].sort((left, right) => right.strike - left.strike)
  const strikeHorizons = forecast.horizons.map((item) => item.horizonSeconds)
  return (
    <section className="panel tastycast-panel" aria-label="TastyCast ensemble">
      <div className="tastycast-heading">
        <div><span className="eyebrow">Predictive ensemble sidecar · underlying only</span><h2>TastyCast</h2></div>
        <div className="tastycast-badges">
          <span className={`quality quality-${forecast.quality.toLowerCase()}`}>{forecast.quality}</span>
          <span>{label(forecast.regime)} · {percent(forecast.regimeConfidence)}</span>
          <span>{forecast.calibrationVersion}</span>
        </div>
      </div>
      <div className="tastycast-horizons">
        {forecast.horizons.map((horizon) => (
          <article key={horizon.horizonSeconds}>
            <strong>{horizonLabel(horizon.horizonSeconds)}</strong>
            <div><span>P↑</span><b>{percent(horizon.probabilityUp)}</b></div>
            <div><span>P50</span><b>{price(horizon.expectedPrice)}</b></div>
            <div><span>{horizon.calibration?.status === 'ACTIVE' ? '80% calibrated' : '80% model'} range</span><b>{price(horizon.path.at(-1)?.p10 ?? horizon.expectedPrice)}–{price(horizon.path.at(-1)?.p90 ?? horizon.expectedPrice)}</b></div>
            <small>{percent(horizon.directionAgreement)} model agreement</small>
            {horizon.calibration && (
              <small className={`conformal-status conformal-${horizon.calibration.status.toLowerCase()}`}>
                {horizon.calibration.status === 'ACTIVE'
                  ? `Coverage ${horizon.calibration.trailingServed80Coverage === null ? '—' : percent(horizon.calibration.trailingServed80Coverage)} · N ${horizon.calibration.sampleSize}`
                  : `Conformal warming ${horizon.calibration.sampleSize}/${horizon.calibration.minimumSamples}`}
              </small>
            )}
          </article>
        ))}
      </div>
      <div className="tastycast-footer">
        <span>{forecast.sourceSampleCount} causal samples · source age {forecast.sourceAgeMs} ms</span>
        <span>Quality describes evidence consistency, not validated edge.</span>
        {unavailable.length > 0 && <span>{unavailable.map((member) => member.model).join(' + ')} unavailable pending validated artifacts</span>}
      </div>
      {visibleStrikes.length > 0 && (
        <div className="strike-map">
          <div className="strike-map-heading">
            <span>Strike crossing map</span>
            <small>Probability underlying touches strike by horizon · uncalibrated</small>
          </div>
          <div className="strike-map-scroll">
            <table>
              <thead>
                <tr><th>Strike</th>{strikeHorizons.map((seconds) => <th key={seconds}>{horizonLabel(seconds)}</th>)}<th>Median touch*</th></tr>
              </thead>
              <tbody>
                {visibleStrikes.map((item) => (
                  <tr key={`${item.side}:${item.strike}`} className={item.side.toLowerCase()}>
                    <td><strong>{item.side === 'UPSIDE' ? '↑' : '↓'} {price(item.strike)}</strong><small>{item.normalizedDistance.toFixed(2)}σ</small></td>
                    {strikeHorizons.map((seconds) => {
                      const probability = item.probabilities.find((candidate) => candidate.horizonSeconds === seconds)?.probabilityTouch
                      return <td key={seconds}>{probability === undefined ? '—' : percent(probability)}</td>
                    })}
                    <td>{item.touchTimeP50Seconds === null ? '—' : `${(item.touchTimeP50Seconds / 60).toFixed(1)}m`}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <p>* Conditional on a touch within the modeled horizon. This is an analytical baseline, not option POP.</p>
        </div>
      )}
      <details className="model-detail">
        <summary>Model detail and ensemble weights · full table on Models</summary>
        <div className="model-detail-scroll">
          <table>
            <thead><tr><th>Model</th><th>Status</th><th>Weight</th><th>P↑</th><th>Expected return</th><th>Sigma</th></tr></thead>
            <tbody>
              {(forecast.horizons[0]?.members ?? []).map((member) => (
                <tr key={`${member.model}:${member.modelVersion}`}>
                  <td><strong>{label(member.model)}</strong><small>{member.modelVersion}</small></td>
                  <td>{member.status}</td>
                  <td>{percent(member.weight)}</td>
                  <td>{member.probabilityUp === null ? '—' : percent(member.probabilityUp)}</td>
                  <td>{member.expectedReturn === null ? '—' : percent(member.expectedReturn)}</td>
                  <td>{member.returnSigma === null ? '—' : percent(member.returnSigma)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </details>
    </section>
  )
}

function sameTastycast(left?: TastyCastView, right?: TastyCastView): boolean {
  if (left === right) return true
  if (!left || !right) return false
  return left.forecastId === right.forecastId
    && left.decisionTimestamp === right.decisionTimestamp
    && left.quality === right.quality
    && left.horizons.length === right.horizons.length
    && left.horizons.every((horizon, index) => {
      const other = right.horizons[index]
      return other !== undefined
        && horizon.probabilityUp === other.probabilityUp
        && horizon.expectedPrice === other.expectedPrice
        && horizon.directionAgreement === other.directionAgreement
    })
}

export const TastyCastPanel = memo(TastyCastPanelView, (previous, next) => sameTastycast(previous.forecast, next.forecast))
