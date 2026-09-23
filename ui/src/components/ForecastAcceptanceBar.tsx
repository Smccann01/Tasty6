import type { ForecastAcceptanceView } from '../domain/view'

const componentLabels: Array<[keyof ForecastAcceptanceView['components'], string]> = [
  ['directionEdge', 'Direction edge'],
  ['calibration', 'Interval calibration'],
  ['modelConsensus', 'Consensus'],
  ['regimeConfidence', 'Regime'],
  ['dataQuality', 'Data quality'],
]

export function ForecastAcceptanceBar({ acceptance }: { acceptance?: ForecastAcceptanceView }) {
  if (!acceptance) {
    return (
      <section className="forecast-acceptance unavailable" aria-label="Forecast acceptance">
        <div><span>2 · Forecast acceptance</span><strong>Not published</strong></div>
        <p>No strategy search is authorized until the causal forecast gate is available.</p>
      </section>
    )
  }

  const accepted = acceptance.disposition !== 'ABSTAIN'
  return (
    <section className={`forecast-acceptance ${accepted ? 'accepted' : 'abstain'}`} aria-label="Forecast acceptance">
      <div className="acceptance-verdict">
        <span>2 · Forecast acceptance</span>
        <strong>{accepted ? 'Accepted for expression search' : 'Abstain · no new strategy'}</strong>
        <small>{label(acceptance.archetype)} · score {percent(acceptance.overallScore)} / {percent(acceptance.minimumScore)} required</small>
      </div>
      <div className="acceptance-components">
        {componentLabels.map(([key, name]) => (
          <div key={key}>
            <span>{name}</span>
            <i><b style={{ width: percent(acceptance.components[key]) }} /></i>
            <strong>{percent(acceptance.components[key])}</strong>
          </div>
        ))}
      </div>
      <div className="acceptance-disposition">
        <span>{(acceptance.authority ?? acceptance.disposition).replaceAll('_', ' ')}</span>
      </div>
      {acceptance.reasonCodes.length > 0 && (
        <div className="acceptance-reasons">
          {acceptance.reasonCodes.map((code) => (
            <small key={code}>{label(code)}</small>
          ))}
        </div>
      )}
    </section>
  )
}

function percent(value: number): string {
  return `${(value * 100).toFixed(0)}%`
}

function label(value: string): string {
  return value.toLowerCase().replaceAll('_', ' ').replace(/\b\w/g, (character) => character.toUpperCase())
}
