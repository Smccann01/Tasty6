import type {
  PredictiveTradeView,
  ResearchDailySummaryView,
  ResearchMetricView,
  ResearchTradeView,
  StrikeModelComparisonView,
  StrikeModelEvidenceView,
} from '../domain/view'
import { ForecastCenter } from './ForecastCenter'

const dollarsFromMicros = (value: number) => {
  const dollars = value / 1_000_000
  const sign = dollars < 0 ? '−' : dollars > 0 ? '+' : ''
  return `${sign}$${Math.abs(dollars).toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`
}

const percent = (value: number | null) => value === null ? '—' : `${(value * 100).toFixed(1)}%`
const label = (value: string) => value.replaceAll('_', ' ')
const tradeTime = (value: string | null) => value === null ? '—' : new Date(value).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
const duration = (seconds: number | null) => {
  if (seconds === null) return 'Open'
  if (seconds < 60) return `${seconds}s`
  const minutes = Math.floor(seconds / 60)
  return seconds % 60 === 0 ? `${minutes}m` : `${minutes}m ${seconds % 60}s`
}
const displayDate = (value: string) => new Date(`${value}T12:00:00`).toLocaleDateString([], {
  weekday: 'short', month: 'short', day: 'numeric', year: 'numeric',
})

export function ResearchDashboard({ view }: { view: PredictiveTradeView }) {
  const report = view.research
  const center = view.v4ForecastCenter
  if (!report) {
    return (
      <section className="research-dashboard panel" aria-label="Research evidence">
        <div className="panel-heading">
          <div><p className="eyebrow">Build 10 evidence</p><h2>Research</h2></div>
          <span className="research-authority neutral">NO PROMOTION AUTHORITY</span>
        </div>
        {center && <ForecastCenter center={center} />}
        <div className="unavailable-state research-empty">
          <strong>Research evidence unavailable</strong>
          <span>No completed, reproducible research report was attached to this projection.</span>
        </div>
      </section>
    )
  }

  const simulation = report.metrics.find((metric) => metric.population === 'SIMULATION_SELECTED')
  const liveSession = report.status === 'LIVE_SESSION_RESEARCH_UNVALIDATED'
  const negative = simulation?.expectancy_micros !== null && simulation?.expectancy_micros !== undefined
    && simulation.expectancy_micros <= 0

  return (
    <section className="research-dashboard panel" aria-label="Research evidence">
      <div className="panel-heading research-heading">
        <div>
          <p className="eyebrow">{liveSession ? 'Live bounded session evidence' : 'Immutable after-cost evidence'}</p>
          <h2>Research</h2>
          <p>{report.experiment_name} · {report.observations.toLocaleString()} observations</p>
        </div>
        <div className="research-badges">
          <span className="research-authority">NO PROMOTION AUTHORITY</span>
          {liveSession && <span className="research-result">UNVALIDATED · IN PROGRESS</span>}
          {negative && <span className="research-result negative">NEGATIVE AFTER-COST EXPECTANCY</span>}
        </div>
      </div>
      <div className="research-scroll">
        <table>
          <thead><tr><th>Population</th><th>Observed</th><th>Completed</th><th>Wins / losses</th><th>Win rate</th><th>Expectancy</th><th>95% CI</th><th>P05 / ES5</th><th>EV / risk</th><th>Total P&amp;L</th><th>Max drawdown</th><th>Slippage</th><th>Fees</th></tr></thead>
          <tbody>{report.metrics.map((metric) => <ResearchRow key={metric.population} metric={metric} />)}</tbody>
        </table>
      </div>
      {center && <ForecastCenter center={center} />}
      {report.strike_model_evidence && <StrikeModelEvidence evidence={report.strike_model_evidence} />}
      <TradeLedger summaries={report.daily_summaries ?? []} trades={report.trades ?? []} />
      <p className="research-lineage">
        code {report.code_version} · fill {report.fill_policy_version} · costs {report.cost_model_version} · source {report.source_sha256} · config {report.config_hash}
      </p>
    </section>
  )
}

function StrikeModelEvidence({ evidence }: { evidence: StrikeModelEvidenceView }) {
  const overall = evidence.comparison.overall
  const improvement = overall?.brierSkillScore ?? null
  return (
    <section className="strike-evidence" aria-label="TastyCast strike model evidence">
      <header className="strike-evidence-heading">
        <div>
          <p className="eyebrow">TastyCast V3.1 shadow campaign</p>
          <h3>Strike model · analytical control vs learned hazard</h3>
          <p>{evidence.evidenceDays} / {evidence.minimumReviewDays} minimum sessions · {evidence.challengerSamples.toLocaleString()} matured barrier outcomes</p>
        </div>
        <span className={`research-result ${evidence.qualification.eligibleForCalibrationReview ? '' : 'neutral'}`}>
          {evidence.qualification.eligibleForCalibrationReview ? 'CALIBRATION REVIEW ELIGIBLE' : 'EVIDENCE ACCUMULATING'}
        </span>
      </header>
      <div className="strike-evidence-kpis">
        <EvidenceKpi label="Grid macro · control" value={evidence.gridMacroBrier.analytical === null ? '—' : evidence.gridMacroBrier.analytical.toFixed(4)} />
        <EvidenceKpi label="Grid macro · hazard" value={evidence.gridMacroBrier.challenger === null ? '—' : evidence.gridMacroBrier.challenger.toFixed(4)} />
        <EvidenceKpi label="Time integrated · control" value={evidence.timeIntegratedBrier.analytical === null ? '—' : evidence.timeIntegratedBrier.analytical.toFixed(4)} />
        <EvidenceKpi label="Time integrated · hazard" value={evidence.timeIntegratedBrier.challenger === null ? '—' : evidence.timeIntegratedBrier.challenger.toFixed(4)} />
        <EvidenceKpi label="Brier skill" value={improvement === null ? '—' : `${(improvement * 100).toFixed(1)}%`} tone={improvement !== null && improvement > 0 ? 'positive' : improvement !== null && improvement < 0 ? 'negative' : ''} />
        <EvidenceKpi label="95% Δ Brier" value={overall?.brierDeltaCi95Lower == null || overall.brierDeltaCi95Upper == null ? '—' : `${overall.brierDeltaCi95Lower.toFixed(4)} → ${overall.brierDeltaCi95Upper.toFixed(4)}`} />
        <EvidenceKpi label="False touch prune" value={percent(evidence.pruning.falseTouchPruneRate)} detail={`${evidence.pruning.falseTouchPrunes} / ${evidence.pruning.maturedRejectedCandidates}`} />
        <EvidenceKpi label="Rejected +modeled EV" value={percent(evidence.pruning.rejectedPositiveModeledEvRate)} detail={`${evidence.pruning.rejectedPositiveModeledEv} compatibility conflicts`} />
        <EvidenceKpi label="Realized false economic prune" value={percent(evidence.pruning.realizedFalseEconomicPruneRate)} detail={`${evidence.pruning.realizedProfitableCounterfactuals} / ${evidence.pruning.realizedCounterfactualTrades} bounded shadow trades`} tone={(evidence.pruning.realizedFalseEconomicPruneRate ?? 0) > 0 ? 'negative' : ''} />
        <EvidenceKpi label="Counterfactual P&L" value={dollarsFromMicros(evidence.pruning.realizedCounterfactualPnlMicros)} detail="research-only rejected sample" tone={moneyTone(evidence.pruning.realizedCounterfactualPnlMicros)} />
        <EvidenceKpi label="Evaluations saved" value={evidence.pruning.estimatedScenarioEvaluationsSaved.toLocaleString()} detail={`~${(evidence.pruning.estimatedComputeSavedMicros / 1000).toFixed(1)}ms`} />
      </div>
      <ComparisonTable title="By regime" comparisons={evidence.comparison.byRegime} />
      <ComparisonTable title="By barrier distance" comparisons={evidence.comparison.byDistance} />
      <HierarchyEvidence evidence={evidence} />
      <p className="strike-evidence-note">Day-block bootstrap · prior-day challenger only · no pruning, ranking, SIM, position, or broker authority.</p>
    </section>
  )
}

function EvidenceKpi({ label: name, value, detail, tone = '' }: { label: string, value: string, detail?: string, tone?: string }) {
  return <div className={`strike-evidence-kpi ${tone}`}><span>{name}</span><strong>{value}</strong>{detail && <small>{detail}</small>}</div>
}

function ComparisonTable({ title, comparisons }: { title: string, comparisons: StrikeModelComparisonView[] }) {
  if (comparisons.length === 0) return null
  return (
    <div className="strike-comparison-table">
      <h4>{title}</h4>
      <div className="research-scroll">
        <table>
          <thead><tr><th>Segment</th><th>Evidence</th><th>N / days</th><th>Analytical</th><th>Hazard</th><th>Skill</th><th>Δ 95% CI</th><th>Touch MAE control / hazard</th></tr></thead>
          <tbody>{comparisons.map((item) => (
            <tr key={item.segment}>
              <td><strong>{label(item.segment)}</strong></td>
              <td><span className={`segment-evidence-status ${item.evidenceStatus.toLowerCase()}`}>{item.evidenceStatus}</span></td>
              <td>{item.samples.toLocaleString()} / {item.evidenceDays}</td>
              <td>{item.analyticalBrier.toFixed(4)}</td>
              <td>{item.challengerBrier.toFixed(4)}</td>
              <td className={(item.brierSkillScore ?? 0) > 0 ? 'positive' : (item.brierSkillScore ?? 0) < 0 ? 'negative' : ''}>{item.brierSkillScore === null ? '—' : `${(item.brierSkillScore * 100).toFixed(1)}%`}</td>
              <td>{item.brierDeltaCi95Lower === null || item.brierDeltaCi95Upper === null ? '—' : `${item.brierDeltaCi95Lower.toFixed(4)} / ${item.brierDeltaCi95Upper.toFixed(4)}`}</td>
              <td>{secondsPair(item.analyticalTouchTimeMaeSeconds, item.challengerTouchTimeMaeSeconds)}</td>
            </tr>
          ))}</tbody>
        </table>
      </div>
    </div>
  )
}

function HierarchyEvidence({ evidence }: { evidence: StrikeModelEvidenceView }) {
  const populated = evidence.hierarchyScoreBuckets.filter((bucket) => bucket.samples > 0)
  if (populated.length === 0) return null
  return (
    <div className="strike-comparison-table">
      <h4>Shadow hierarchy score → realized trade result · conditional on SIM selection</h4>
      <div className="research-scroll"><table><thead><tr><th>Score bucket</th><th>Trades</th><th>Win rate</th><th>Expectancy</th><th>Total P&amp;L</th></tr></thead>
        <tbody>{populated.map((bucket) => <tr key={bucket.minimumScore}>
          <td>{bucket.minimumScore.toFixed(1)}–{bucket.maximumScore.toFixed(1)}</td><td>{bucket.samples}</td><td>{percent(bucket.winRate)}</td>
          <td>{bucket.expectancyMicros === null ? '—' : dollarsFromMicros(bucket.expectancyMicros)}</td><td>{dollarsFromMicros(bucket.totalPnlMicros)}</td>
        </tr>)}</tbody></table></div>
    </div>
  )
}

const secondsPair = (control: number | null, challenger: number | null) => control === null || challenger === null
  ? '—'
  : `${Math.round(control)}s / ${Math.round(challenger)}s`

function TradeLedger({ summaries, trades }: { summaries: ResearchDailySummaryView[], trades: ResearchTradeView[] }) {
  if (trades.length === 0) {
    return (
      <section className="research-trade-ledger empty" aria-label="Research trade ledger">
        <div><p className="eyebrow">Trade audit</p><h3>Individual trades</h3></div>
        <p>Detailed per-trade evidence will appear as filled SIM positions are published by the current session engine.</p>
      </section>
    )
  }
  const summariesByDate = new Map(summaries.map((summary) => [summary.trading_date, summary]))
  const dates = [...new Set(trades.map((trade) => trade.trading_date))].sort().reverse()
  return (
    <section className="research-trade-ledger" aria-label="Research trade ledger">
      <div className="research-ledger-heading">
        <div><p className="eyebrow">Authoritative SIM trade audit</p><h3>Trades by date</h3></div>
        <span>{trades.length.toLocaleString()} filled trades</span>
      </div>
      {dates.map((date) => (
        <DailyTrades
          key={date}
          date={date}
          summary={summariesByDate.get(date)}
          trades={trades.filter((trade) => trade.trading_date === date)}
        />
      ))}
    </section>
  )
}

function DailyTrades({ date, summary, trades }: {
  date: string
  summary?: ResearchDailySummaryView
  trades: ResearchTradeView[]
}) {
  return (
    <article className="research-day">
      <header className="research-day-heading">
        <div><span className="eyebrow">Trading date</span><h4>{displayDate(date)}</h4></div>
        {summary && (
          <div className="research-day-metrics">
            <DailyMetric label="Filled" value={summary.filled_trades.toLocaleString()} />
            <DailyMetric label="Completed" value={summary.completed_trades.toLocaleString()} detail={`${summary.open_trades} open`} />
            <DailyMetric label="Wins / losses" value={`${summary.wins} / ${summary.losses}`} />
            <DailyMetric label="Win rate" value={percent(summary.win_rate)} />
            <DailyMetric label="Realized P&L" value={dollarsFromMicros(summary.realized_pnl_micros)} tone={moneyTone(summary.realized_pnl_micros)} />
            <DailyMetric label="Expectancy" value={summary.expectancy_micros === null ? '—' : dollarsFromMicros(summary.expectancy_micros)} tone={moneyTone(summary.expectancy_micros)} />
            <DailyMetric label="Max drawdown" value={dollarsFromMicros(-summary.maximum_drawdown_micros)} tone="negative" />
          </div>
        )}
      </header>
      <div className="research-trades-scroll">
        <table className="research-trades-table">
          <thead><tr><th>Opened</th><th>Symbol</th><th>Expression</th><th>Legs</th><th>Exit</th><th>Result</th><th>Realized / MTM</th><th>Return / risk</th><th>POP entry → exit</th><th>Held</th><th>Audit</th></tr></thead>
          <tbody>{trades.map((trade) => <TradeRow key={trade.trade_id} trade={trade} />)}</tbody>
        </table>
      </div>
    </article>
  )
}

function DailyMetric({ label: name, value, detail, tone = '' }: { label: string, value: string, detail?: string, tone?: string }) {
  return <div className={`research-day-metric ${tone}`}><span>{name}</span><strong>{value}</strong>{detail && <small>{detail}</small>}</div>
}

function TradeRow({ trade }: { trade: ResearchTradeView }) {
  const pnlTone = trade.pnl_micros === null ? '' : moneyTone(trade.pnl_micros)
  return (
    <tr>
      <td><strong>{tradeTime(trade.opened_at)}</strong>{trade.closed_at && <small>→ {tradeTime(trade.closed_at)}</small>}</td>
      <td><strong>{trade.symbol}</strong><small>Qty {trade.quantity}</small></td>
      <td>{label(trade.structure)}</td>
      <td className="trade-legs">{trade.legs.map((leg) => <span key={leg.contract_id}>{leg.action} {(leg.strike_micros / 1_000_000).toFixed(1)}{leg.side === 'CALL' ? 'C' : 'P'}</span>)}</td>
      <td>{trade.exit_trigger === null ? '—' : label(trade.exit_trigger)}</td>
      <td><span className={`trade-result result-${trade.result.toLowerCase()}`}>{trade.result}</span></td>
      <td className={pnlTone}>{trade.pnl_micros === null ? '—' : dollarsFromMicros(trade.pnl_micros)}</td>
      <td>{percent(trade.return_on_defined_risk)}</td>
      <td>{percent(trade.entry_probability_profit)} → {percent(trade.exit_probability_profit)}</td>
      <td>{duration(trade.duration_seconds)}</td>
      <td>
        <details className="trade-audit">
          <summary>Details</summary>
          <div>
            <span>Entry cash flow <strong>{dollarsFromMicros(trade.entry_cash_flow_micros)}</strong></span>
            <span>Exit cash flow <strong>{trade.exit_cash_flow_micros === null ? '—' : dollarsFromMicros(trade.exit_cash_flow_micros)}</strong></span>
            <span>Maximum risk <strong>{dollarsFromMicros(-trade.maximum_loss_micros)}</strong></span>
            <span>Fees <strong>{trade.fees_micros === null ? '—' : dollarsFromMicros(-trade.fees_micros)}</strong></span>
            <code>{trade.trade_id}</code>
            <code>prediction {trade.prediction_id}</code>
            <code>candidate {trade.candidate_id}</code>
            <code>policy {trade.policy_version}</code>
          </div>
        </details>
      </td>
    </tr>
  )
}

function moneyTone(value: number | null) {
  if (value === null) return ''
  return value > 0 ? 'positive' : value < 0 ? 'negative' : ''
}

function ResearchRow({ metric }: { metric: ResearchMetricView }) {
  const expectancyClass = metric.expectancy_micros === null ? '' : metric.expectancy_micros > 0 ? 'positive' : 'negative'
  return (
    <tr>
      <td><strong>{label(metric.population)}</strong></td>
      <td>{metric.observations.toLocaleString()}</td>
      <td>{metric.completed_trades.toLocaleString()}</td>
      <td>{metric.wins.toLocaleString()} / {metric.losses.toLocaleString()}</td>
      <td>{percent(metric.win_rate)}</td>
      <td className={expectancyClass}>{metric.expectancy_micros === null ? '—' : dollarsFromMicros(metric.expectancy_micros)}</td>
      <td>{metric.expectancy_ci95_lower_micros == null || metric.expectancy_ci95_upper_micros == null
        ? '—'
        : `${dollarsFromMicros(metric.expectancy_ci95_lower_micros)} / ${dollarsFromMicros(metric.expectancy_ci95_upper_micros)}`}</td>
      <td>{metric.pnl_p05_micros == null || metric.expected_shortfall_5_micros == null
        ? '—'
        : `${dollarsFromMicros(metric.pnl_p05_micros)} / ${dollarsFromMicros(metric.expected_shortfall_5_micros)}`}</td>
      <td>{metric.return_on_defined_risk == null ? '—' : `${(metric.return_on_defined_risk * 100).toFixed(1)}%`}</td>
      <td className={metric.total_pnl_micros < 0 ? 'negative' : metric.total_pnl_micros > 0 ? 'positive' : ''}>{dollarsFromMicros(metric.total_pnl_micros)}</td>
      <td>{dollarsFromMicros(-metric.maximum_drawdown_micros)}</td>
      <td>{dollarsFromMicros(-metric.total_slippage_micros)}</td>
      <td>{dollarsFromMicros(-metric.total_fees_micros)}</td>
    </tr>
  )
}
