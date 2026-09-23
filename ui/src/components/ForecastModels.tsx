import { memo } from 'react'
import type { PredictiveTradeView, TastyCastHorizonView, TastyCastMemberView } from '../domain/view'
import { ForecastCenter } from './ForecastCenter'

const percent = (value: number | null | undefined) => value == null ? '—' : `${(value * 100).toFixed(1)}%`
const label = (value: string) => value.replaceAll('_', ' ')
const horizonLabel = (seconds: number) => seconds < 60 ? `${seconds}s` : `${seconds / 60}m`

function ForecastModelsView({ view }: { view: PredictiveTradeView }) {
  const forecast = view.tastycast
  const horizons = forecast?.horizons ?? []
  const models = ensembleRows(horizons)
  const center = view.v4ForecastCenter
  return (
    <section className="forecast-models panel" aria-label="Forecast models">
      <header className="panel-heading">
        <div>
          <p className="eyebrow">Every published model for this symbol</p>
          <h2>Forecast models</h2>
          <p>{view.symbol} · served ensemble {forecast?.ensembleVersion ?? 'unavailable'}</p>
        </div>
        <span className="research-authority">{center ? 'RESEARCH ONLY · V4 ATTACHED' : 'OPERATOR ENSEMBLE'}</span>
      </header>

      {models.length === 0 ? (
        <div className="unavailable-state">
          <strong>No ensemble members published</strong>
          <span>TastyCast model rows appear after the sidecar attaches a causal ensemble to this projection.</span>
        </div>
      ) : (
        <div className="forecast-model-grid">
          {models.map((row) => {
            const primary = row.byHorizon.get(horizons[0]?.horizonSeconds ?? 0) ?? row.member
            return (
              <article
                key={row.member.model}
                className={`forecast-model-card ${primary.status === 'UNAVAILABLE' ? 'unavailable' : ''}`}
              >
                <header>
                  <div className="forecast-model-id">
                    <strong>{label(row.member.model)}</strong>
                    <small>{shortVersion(row.member.modelVersion)}</small>
                  </div>
                  <span className={`segment-evidence-status ${primary.status === 'ACTIVE' ? 'reviewable' : ''}`}>
                    {primary.status}
                  </span>
                </header>
                <div className="forecast-weight" title={`Weight ${percent(primary.weight)}`}>
                  <i style={{ width: `${Math.max(0, Math.min(1, primary.weight)) * 100}%` }} />
                </div>
                <div className="forecast-model-horizons">
                  {horizons.map((horizon) => (
                    <div key={horizon.horizonSeconds}>
                      <span>{horizonLabel(horizon.horizonSeconds)}</span>
                      <b>{percent(row.byHorizon.get(horizon.horizonSeconds)?.probabilityUp)}</b>
                    </div>
                  ))}
                </div>
              </article>
            )
          })}
        </div>
      )}

      {center ? (
        <ForecastCenter center={center} />
      ) : (
        <div className="unavailable-state forecast-models-v4">
          <strong>V4 Forecast Center not on this snapshot</strong>
          <span>
            Frozen controls A0–A5 appear when the session engine publishes model-forecasts.
            Research only · pruning not authorized · LIVE NONE.
          </span>
        </div>
      )}
    </section>
  )
}

export const ForecastModels = memo(ForecastModelsView, (previous, next) => (
  previous.view.symbol === next.view.symbol
    && previous.view.tastycast?.forecastId === next.view.tastycast?.forecastId
    && previous.view.tastycast?.decisionTimestamp === next.view.tastycast?.decisionTimestamp
    && previous.view.tastycast?.horizons[0]?.probabilityUp === next.view.tastycast?.horizons[0]?.probabilityUp
    && previous.view.v4ForecastCenter?.generatedAt === next.view.v4ForecastCenter?.generatedAt
))

export function ensembleModelCount(view: PredictiveTradeView): number {
  return ensembleRows(view.tastycast?.horizons ?? []).length
}

function shortVersion(value: string): string {
  return value.replace(/^TASTYCAST_/, '').replaceAll('_', ' ')
}

function ensembleRows(horizons: TastyCastHorizonView[]): Array<{ member: TastyCastMemberView; byHorizon: Map<number, TastyCastMemberView> }> {
  const byModel = new Map<string, { member: TastyCastMemberView; byHorizon: Map<number, TastyCastMemberView> }>()
  for (const horizon of horizons) {
    for (const member of horizon.members) {
      const row = byModel.get(member.model) ?? { member, byHorizon: new Map() }
      row.byHorizon.set(horizon.horizonSeconds, member)
      byModel.set(member.model, row)
    }
  }
  return [...byModel.values()]
}
