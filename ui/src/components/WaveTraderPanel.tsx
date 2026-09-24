import type { WaveTraderView } from '../domain/view'

const percent = (value: number) => `${(value * 100).toFixed(0)}%`
const label = (value: string) => value.replaceAll('_', ' ')
const horizon = (seconds: number) => seconds < 60 ? `${seconds}s` : `${seconds / 60}m`

export function WaveTraderPanel({ evaluation }: { evaluation?: WaveTraderView }) {
  if (!evaluation) {
    return (
      <section className="panel wave-panel unavailable" aria-label="Wave Trader">
        <span className="eyebrow">SIM / research challenger</span>
        <h2>Wave Trader awaiting causal evidence</h2>
        <p>The control path remains unchanged while the Wave sidecar warms its rolling windows.</p>
      </section>
    )
  }
  const forecast = evaluation.forecast
  return (
    <section className="panel wave-panel" aria-label="Wave Trader">
      <div className="wave-heading">
        <div><span className="eyebrow">SCAN → DETECT → FOCUS → ATTACK</span><h2>Wave Trader</h2></div>
        <div className="wave-badges">
          <span className={`action-${evaluation.action.state.toLowerCase()}`}>{evaluation.action.state}</span>
          <span>{label(evaluation.wave.state)}</span>
          <span className={`attack-${evaluation.attack.disposition.toLowerCase()}`}>{evaluation.attack.disposition}</span>
          <span>{evaluation.activation ? 'QUALIFIED SIM GATE' : 'SHADOW'}</span>
        </div>
      </div>
      <div className="wave-summary">
        <article><span>Action</span><strong>{evaluation.action.score.toFixed(0)}</strong><small>{evaluation.action.direction_bias} · liquidity {evaluation.action.liquidity_score.toFixed(0)}</small></article>
        <article><span>Condition</span><strong>{label(evaluation.wave.condition)}</strong><small>{evaluation.wave.wave_id ?? 'No active WaveId'}</small></article>
        <article><span>Remaining MFE / MAE</span><strong>{forecast ? `${forecast.expected_remaining_mfe_bps.toFixed(1)} / ${forecast.expected_remaining_mae_bps.toFixed(1)} bps` : '—'}</strong><small>{forecast ? `${forecast.expected_remaining_seconds}s expected · age ${forecast.wave_age_seconds}s` : 'No confirmed forecast'}</small></article>
        <article><span>Attack gate</span><strong>{label(evaluation.attack.disposition)}</strong><small>{evaluation.attack.reason_codes[0] ?? 'No reason code'}</small></article>
      </div>
      {forecast && (
        <div className="wave-horizons">
          {forecast.continuation.map((item) => {
            const exhaustion = forecast.exhaustion.find((candidate) => candidate.horizon_seconds === item.horizon_seconds)?.probability
            const reversal = forecast.reversal.find((candidate) => candidate.horizon_seconds === item.horizon_seconds)?.probability
            return (
              <article key={item.horizon_seconds}>
                <strong>{horizon(item.horizon_seconds)}</strong>
                <span>Continue <b>{percent(item.probability)}</b></span>
                <span>Exhaust <b>{exhaustion === undefined ? '—' : percent(exhaustion)}</b></span>
                <span>Reverse <b>{reversal === undefined ? '—' : percent(reversal)}</b></span>
              </article>
            )
          })}
        </div>
      )}
      <footer>
        <span>{forecast ? `${forecast.quality} quality · ${percent(forecast.confidence)} confidence` : 'Observation only'}</span>
        <strong>{evaluation.activation ? 'QUALIFIED SIM SELECTION GATE' : 'SHADOW'} · NO BROKER-WRITE AUTHORITY</strong>
      </footer>
    </section>
  )
}
