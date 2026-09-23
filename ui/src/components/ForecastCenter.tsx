import type { V4ForecastCenterModelView, V4ForecastCenterView } from '../domain/view'

const percent = (value: number | null) => value === null ? '—' : `${(value * 100).toFixed(1)}%`
const label = (value: string) => value.replaceAll('_', ' ')

export function ForecastCenter({ center }: { center: V4ForecastCenterView }) {
  return (
    <section className="forecast-center strike-evidence" aria-label="TastyCast V4 Forecast Center">
      <header className="strike-evidence-heading">
        <div>
          <p className="eyebrow">TastyCast V4 research center</p>
          <h3>Forecast Center · frozen controls A0–A5</h3>
          <p>
            {center.symbol ?? 'No live symbol'} · {center.horizonSeconds / 60}m horizon
            {center.skill.evidenceDays !== null ? ` · ${center.skill.evidenceDays} skill-matrix days` : ''}
          </p>
        </div>
        <div className="research-badges">
          <span className="research-authority">RESEARCH ONLY</span>
          <span className="research-result neutral">STRIKE PRUNING NOT AUTHORIZED</span>
        </div>
      </header>
      <div className="strike-evidence-kpis">
        <EvidenceKpi label="Live trading" value="NONE" />
        <EvidenceKpi label="Pruning" value="NOT AUTHORIZED" />
        <EvidenceKpi label="Target first" value={percent(center.competingRisk?.targetFirst ?? null)} />
        <EvidenceKpi label="Stop first" value={percent(center.competingRisk?.stopFirst ?? null)} />
        <EvidenceKpi label="Neither" value={percent(center.competingRisk?.neither ?? null)} />
        <EvidenceKpi
          label="ATM IV change"
          value={center.ivForecast === null ? '—' : `${center.ivForecast.atmIvChange.toFixed(2)} pts`}
        />
        <EvidenceKpi
          label="Campaign e-value"
          value={center.campaign.eValue === null ? '—' : center.campaign.eValue.toFixed(2)}
          detail={center.campaign.assignedLifecycle ? label(center.campaign.assignedLifecycle) : 'no live campaign'}
        />
      </div>
      <div className="strike-comparison-table">
        <h4>Per-model 1.0σ upside P(touch) · 5m</h4>
        <div className="research-scroll">
          <table>
            <thead>
              <tr>
                <th>Model</th>
                <th>Live</th>
                <th>P(touch)</th>
                <th>Skill</th>
                <th>Days / N</th>
                <th>Brier</th>
                <th>BSS vs best</th>
                <th>Authority</th>
              </tr>
            </thead>
            <tbody>
              {center.models.map((model) => (
                <ModelRow key={model.modelId} model={model} />
              ))}
            </tbody>
          </table>
        </div>
      </div>
      <p className="strike-evidence-note">
        Research display only. This panel cannot change ranking, SIM selection, compatibility pruning,
        or LIVE. HARD_AUTHORITY is never implied.
      </p>
    </section>
  )
}

function ModelRow({ model }: { model: V4ForecastCenterModelView }) {
  const skill = model.brierSkillVsBestIncumbent
  return (
    <tr>
      <td>
        <strong>{model.modelId} · {model.name}</strong>
      </td>
      <td>
        <span className={`segment-evidence-status ${model.status === 'AVAILABLE' ? 'reviewable' : ''}`}>
          {model.status}
        </span>
      </td>
      <td>{percent(model.probabilityTouch)}</td>
      <td>
        {model.skillStatus === null
          ? '—'
          : <span className={`segment-evidence-status ${model.skillStatus.toLowerCase()}`}>{model.skillStatus}</span>}
      </td>
      <td>
        {model.uniqueDays === null || model.sampleCount === null
          ? '—'
          : `${model.uniqueDays} / ${model.sampleCount.toLocaleString()}`}
      </td>
      <td>{model.meanBrier === null ? '—' : model.meanBrier.toFixed(4)}</td>
      <td className={skill !== null && skill > 0 ? 'positive' : skill !== null && skill < 0 ? 'negative' : ''}>
        {skill === null ? '—' : `${(skill * 100).toFixed(1)}%`}
      </td>
      <td>{label(model.authority)}</td>
    </tr>
  )
}

function EvidenceKpi({ label: name, value, detail }: { label: string, value: string, detail?: string }) {
  return (
    <div className="strike-evidence-kpi">
      <span>{name}</span>
      <strong>{value}</strong>
      {detail && <small>{detail}</small>}
    </div>
  )
}
