import { useState } from 'react'
import { areaPath, linePath, linearScale } from '../chart/geometry'
import type { PredictiveTradeView, SpreadKind, SpreadView } from '../domain/view'

const money = (value: number) => `${value < 0 ? '−' : ''}$${Math.abs(value).toFixed(2)}`
const percent = (value: number) => `${(value * 100).toFixed(1)}%`

const kindLabels: Record<SpreadKind, string> = {
  BULL_CALL_DEBIT: 'Bull call debit spread',
  BULL_PUT_CREDIT: 'Bull put credit spread',
  BEAR_PUT_DEBIT: 'Bear put debit spread',
  BEAR_CALL_CREDIT: 'Bear call credit spread',
}

export function SpreadLab({ view }: { view: PredictiveTradeView }) {
  const [selectedId, setSelectedId] = useState(view.spreads[0]?.candidateId ?? '')
  const selected = view.spreads.find((spread) => spread.candidateId === selectedId) ?? view.spreads[0]

  if (!selected) {
    return (
      <section className="spread-lab panel" aria-label="Defined-risk Spread Lab">
        <div className="panel-heading">
          <div><p className="eyebrow">Two-leg probability engine</p><h2>Defined-Risk Spread Lab</h2></div>
          <span className="count-chip">0 structures</span>
        </div>
        <div className="unavailable-state wide">
          <strong>Defined-risk optimizer unavailable</strong>
          <span>{view.availability.spreads} · no spread evidence has been published for this snapshot</span>
        </div>
      </section>
    )
  }

  return (
    <section className="spread-lab panel" aria-label="Defined-risk Spread Lab">
      <div className="panel-heading spread-heading">
        <div><p className="eyebrow">Distribution evidence · not an order</p><h2>Defined-Risk Spread Lab</h2></div>
        <span className="count-chip">{view.spreads.length} structures</span>
      </div>
      <div className="spread-summary">
        <div className="spread-identity">
          <span className={`direction-badge ${selected.kind.startsWith('BULL') ? 'bull' : 'bear'}`}>{kindLabels[selected.kind]}</span>
          <h3>{legLabel(selected.longLeg)} <span>/</span> {legLabel(selected.shortLeg)}</h3>
          <p>{selected.expiration} · net {selected.priceEffect.toLowerCase()} {money(selected.netPrice)} · width {money(selected.width)}</p>
          <p>Authority {selected.authorityLevel.replaceAll('_', ' ')} · Scenario {selected.scenarioSetId}</p>
          <div className="ranking-tags">
            {selected.rankingLabels.length > 0
              ? selected.rankingLabels.map((label) => <span key={label}>{label.replaceAll('_', ' ')}</span>)
              : <span>ELIGIBLE · UNLABELED</span>}
          </div>
        </div>
        <div className="spread-metrics">
          <Metric
            label={selected.calibratedProbabilityProfit === null ? 'Modeled POP' : 'Calibrated POP'}
            value={percent(selected.calibratedProbabilityProfit ?? selected.rawProbabilityProfit)}
            detail={selected.calibratedProbabilityProfit === null ? 'uncalibrated scenario estimate' : `raw ${percent(selected.rawProbabilityProfit)}`}
            positive
          />
          <Metric label="Expected P&L" value={money(selected.expectedPnl)} detail={`median ${money(selected.medianPnl)}`} positive={selected.expectedPnl > 0} />
          <Metric label="Return on risk" value={percent(selected.expectedReturnOnRisk)} detail={`max risk ${money(selected.maxLoss)}`} positive={selected.expectedReturnOnRisk > 0} />
          <Metric label="Target before stop" value={percent(selected.probabilityTarget)} detail={`stop ${percent(selected.probabilityStop)}`} />
          <Metric label="Tail loss · P05" value={money(selected.pnlQuantiles.p05)} detail={`ES05 ${money(selected.expectedShortfall05)}`} />
          <Metric
            label="Calibration"
            value={selected.calibrationSampleSize === null ? 'UNCALIBRATED' : `N ${selected.calibrationSampleSize.toLocaleString()}`}
            detail={selected.calibrationError === null ? 'no empirical claim' : `error ${percent(selected.calibrationError)}`}
          />
        </div>
      </div>

      <div className="spread-visual-grid">
        <SpreadPayoffChart view={view} spread={selected} />
        <aside className="spread-evidence">
          <h3>Probability mass by payoff zone</h3>
          <ZoneBar spread={selected} />
          <dl>
            <div><dt>Max profit</dt><dd>{percent(selected.payoffZones.maxProfit)}</dd></div>
            <div><dt>Profit below max</dt><dd>{percent(selected.payoffZones.profitBelowMax)}</dd></div>
            <div><dt>Loss above max loss</dt><dd>{percent(selected.payoffZones.lossAboveMaxLoss)}</dd></div>
            <div><dt>Max loss</dt><dd>{percent(selected.payoffZones.maxLoss)}</dd></div>
          </dl>
          <h3>P&amp;L distribution</h3>
          <div className="quantile-strip" aria-label="Spread P and L quantiles">
            {(['p05', 'p25', 'p50', 'p75', 'p95'] as const).map((key) => (
              <div key={key}><span>{key.toUpperCase()}</span><strong>{money(selected.pnlQuantiles[key])}</strong></div>
            ))}
          </div>
          <p className="spread-lineage">{selected.scenarioSetId} · {selected.versions.scenarioSet} · {selected.versions.calibration} · {selected.versions.rankingPolicy}</p>
        </aside>
      </div>

      <div className="spread-alternatives">
        <table>
          <thead><tr><th>Structure</th><th>Type</th><th>Modeled / Cal POP</th><th>EV</th><th>EV / Risk</th><th>Max risk</th><th>Liquidity</th><th>Category</th></tr></thead>
          <tbody>
            {view.spreads.map((spread) => (
              <tr key={spread.candidateId} className={spread.candidateId === selected.candidateId ? 'selected' : ''}>
                <td><button type="button" aria-label={`Select spread ${legLabel(spread.longLeg)} by ${legLabel(spread.shortLeg)}`} onClick={() => setSelectedId(spread.candidateId)}>{legLabel(spread.longLeg)} / {legLabel(spread.shortLeg)}</button></td>
                <td>{kindLabels[spread.kind]}</td>
                <td>{percent(spread.calibratedProbabilityProfit ?? spread.rawProbabilityProfit)}</td>
                <td className={spread.expectedPnl >= 0 ? 'positive' : 'negative'}>{money(spread.expectedPnl)}</td>
                <td>{percent(spread.expectedReturnOnRisk)}</td>
                <td>{money(spread.maxLoss)}</td>
                <td>{spread.liquidityScore.toFixed(0)}</td>
                <td>{spread.rankingLabels.map((label) => label.replaceAll('_', ' ')).join(' · ') || 'Pareto eligible'}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  )
}

function Metric({ label, value, detail, positive: isPositive }: { label: string; value: string; detail: string; positive?: boolean }) {
  return <div><span>{label}</span><strong className={isPositive ? 'positive' : undefined}>{value}</strong><small>{detail}</small></div>
}

function legLabel(leg: SpreadView['longLeg']): string {
  return `${leg.strike.toFixed(1)}${leg.side === 'CALL' ? 'C' : 'P'}`
}

function ZoneBar({ spread }: { spread: SpreadView }) {
  const zones = spread.payoffZones
  return (
    <div className="zone-bar" aria-label="Payoff-zone probability distribution">
      <i className="zone-max-profit" style={{ width: `${zones.maxProfit * 100}%` }} />
      <i className="zone-profit" style={{ width: `${zones.profitBelowMax * 100}%` }} />
      <i className="zone-loss" style={{ width: `${zones.lossAboveMaxLoss * 100}%` }} />
      <i className="zone-max-loss" style={{ width: `${zones.maxLoss * 100}%` }} />
    </div>
  )
}

function SpreadPayoffChart({ view, spread }: { view: PredictiveTradeView; spread: SpreadView }) {
  const width = 920
  const height = 330
  const margin = { left: 58, right: 18, top: 22, bottom: 34 }
  const prices = [view.underlyingPrice, spread.longLeg.strike, spread.shortLeg.strike, spread.breakeven, ...view.forecast.flatMap((point) => [point.p10, point.p90])]
  const minimum = Math.min(...prices)
  const maximum = Math.max(...prices)
  const padding = Math.max((maximum - minimum) * 0.16, view.underlyingPrice * 0.005)
  const y = linearScale(minimum - padding, maximum + padding, height - margin.bottom, margin.top)
  const horizon = view.horizonMinutes ?? view.forecast.at(-1)?.minute ?? 1
  const x = linearScale(0, horizon, margin.left, width - margin.right)
  const lower = view.forecast.map((point) => ({ x: x(point.minute), y: y(point.p10) }))
  const upper = view.forecast.map((point) => ({ x: x(point.minute), y: y(point.p90) }))
  const median = view.forecast.map((point) => ({ x: x(point.minute), y: y(point.p50) }))
  const bullish = spread.kind.startsWith('BULL')
  const lowerStrike = Math.min(spread.longLeg.strike, spread.shortLeg.strike)
  const upperStrike = Math.max(spread.longLeg.strike, spread.shortLeg.strike)
  const zoneBoundaries = [...new Set([lowerStrike, spread.breakeven, upperStrike])].sort((left, right) => left - right)

  return (
    <div className="spread-chart-wrap">
      <svg className="spread-payoff-chart" viewBox={`0 0 ${width} ${height}`} role="img" aria-label={`${kindLabels[spread.kind]} payoff zones over the underlying forecast`}>
        <defs>
          <linearGradient id="spreadForecastCone" x1="0" x2="1"><stop stopColor="#8ea4bb" stopOpacity=".18"/><stop offset="1" stopColor="#8ea4bb" stopOpacity=".04"/></linearGradient>
        </defs>
        <ZoneRects boundaries={zoneBoundaries} y={y} top={margin.top} bottom={height - margin.bottom} bullish={bullish} />
        {[minimum, (minimum + maximum) / 2, maximum].map((value) => <g key={value}><line className="grid-line" x1={margin.left} x2={width - margin.right} y1={y(value)} y2={y(value)} /><text className="axis-label" x={margin.left - 9} y={y(value) + 4} textAnchor="end">${value.toFixed(0)}</text></g>)}
        {lower.length > 1 && <path className="spread-forecast-cone" d={areaPath(lower, upper)} />}
        {median.length > 1 && <path className="underlying-forecast-path" d={linePath(median)} />}
        <SpreadLine value={spread.longLeg.strike} label={`LONG ${legLabel(spread.longLeg)}`} y={y} width={width} margin={margin} css="long" />
        <SpreadLine value={spread.shortLeg.strike} label={`SHORT ${legLabel(spread.shortLeg)}`} y={y} width={width} margin={margin} css="short" />
        <SpreadLine value={spread.breakeven} label={`BE ${spread.breakeven.toFixed(2)}`} y={y} width={width} margin={margin} css="breakeven" />
        <circle className="now-dot" cx={margin.left} cy={y(view.underlyingPrice)} r="5" />
        <text className="now-label" x={margin.left + 9} y={y(view.underlyingPrice) - 8}>NOW ${view.underlyingPrice.toFixed(2)}</text>
        <text className="axis-time" x={margin.left} y={height - 11}>NOW</text>
        <text className="axis-time" x={width - margin.right} y={height - 11} textAnchor="end">+{horizon}m</text>
      </svg>
      <div className="spread-chart-key"><span>Neutral cone = one underlying forecast</span><span>Horizontal levels = both spread legs and breakeven</span></div>
    </div>
  )
}

function SpreadLine({ value, label, y, width, margin, css }: { value: number; label: string; y: (value: number) => number; width: number; margin: { left: number; right: number }; css: string }) {
  return <g><line className={`spread-level ${css}`} x1={margin.left} x2={width - margin.right} y1={y(value)} y2={y(value)} /><text className={`spread-level-label ${css}`} x={width - margin.right - 4} y={y(value) - 5} textAnchor="end">{label}</text></g>
}

function ZoneRects({ boundaries, y, top, bottom, bullish }: { boundaries: number[]; y: (value: number) => number; top: number; bottom: number; bullish: boolean }) {
  const [low, middle, high] = boundaries
  const bands = [top, y(high), y(middle), y(low), bottom]
  const classes = bullish
    ? ['max-profit', 'profit', 'loss', 'max-loss']
    : ['max-loss', 'loss', 'profit', 'max-profit']
  return <>{classes.map((name, index) => <rect key={name} className={`payoff-zone ${name}`} x="58" width="844" y={bands[index]} height={Math.max(0, bands[index + 1] - bands[index])} />)}</>
}
