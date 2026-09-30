import { useState, type ReactNode } from 'react'
import { areaPath, downsampleSeries, linePath, linearScale } from '../chart/geometry'
import type { ContractView, OptionReferenceView, PositionView, PredictiveTradeView, WaveChartHorizonView } from '../domain/view'
import { PredictiveChart } from './PredictiveChart'

type ChartMode = 'WAVE' | 'OPTION' | 'RESEARCH'

interface WaveChartV2Props {
  view: PredictiveTradeView
  callContract?: ContractView
  putContract?: ContractView
  callReference?: OptionReferenceView
  putReference?: OptionReferenceView
  position?: PositionView
  onPause: () => void
  onResume: () => void
}

const width = 1160
const height = 390
const plot = { left: 62, right: 1128, top: 28, bottom: 286 }
const volume = { top: 310, bottom: 364 }
const horizonChoices = [60, 300, 900, 1800] as const

export function WaveChartV2(props: WaveChartV2Props) {
  const [mode, setMode] = useState<ChartMode>(() => props.view.waveChart ? 'WAVE' : 'OPTION')
  const [horizonSeconds, setHorizonSeconds] = useState(() => props.view.waveChart
    ? props.view.waveChart.defaultHorizonSeconds
    : (props.view.horizonMinutes ?? 5) * 60)
  const chart = props.view.waveChart
  const horizon = chart?.horizons.find((candidate) => candidate.horizonSeconds === horizonSeconds)
  const legacyView = horizon ? horizonView(props.view, horizon) : props.view

  return (
    <section className="panel wave-chart-shell" aria-label="Wave Chart V2">
      <header className="wave-chart-toolbar">
        <div className="wave-chart-modes" aria-label="Chart mode">
          {(['WAVE', 'OPTION', 'RESEARCH'] as const).map((candidate) => (
            <button key={candidate} type="button" className={mode === candidate ? 'active' : ''} onClick={() => setMode(candidate)}>{candidate}</button>
          ))}
        </div>
        <div className="wave-chart-horizons" aria-label="Analysis horizon">
          {horizonChoices.map((seconds) => (
            <button
              key={seconds}
              type="button"
              className={horizonSeconds === seconds ? 'active' : ''}
              aria-pressed={horizonSeconds === seconds}
              onClick={() => setHorizonSeconds(seconds)}
            >{seconds / 60}m</button>
          ))}
        </div>
        <span className={horizonSeconds > 300 ? 'wave-context-label context' : 'wave-context-label'}>
          {horizonSeconds > 300 ? 'Context only · 10m max hold' : horizonSeconds === 300 ? 'Primary trade view' : 'Ignition view'}
        </span>
      </header>

      {mode === 'WAVE' ? (
        chart && horizon
          ? <WaveOperatorView chart={chart} horizon={horizon} />
          : <WaveUnavailable />
      ) : (
        <div className="wave-legacy-chart" data-mode={mode.toLowerCase()}>
          <PredictiveChart
            view={legacyView}
            callContract={mode === 'OPTION' && horizonSeconds === (props.view.horizonMinutes ?? 5) * 60 ? props.callContract : undefined}
            putContract={mode === 'OPTION' && horizonSeconds === (props.view.horizonMinutes ?? 5) * 60 ? props.putContract : undefined}
            callReference={mode === 'OPTION' ? props.callReference : undefined}
            putReference={mode === 'OPTION' ? props.putReference : undefined}
            position={mode === 'OPTION' ? props.position : undefined}
            onPause={props.onPause}
            onResume={props.onResume}
          />
        </div>
      )}
    </section>
  )
}

function WaveUnavailable() {
  return (
    <div className="wave-chart-unavailable" role="status">
      <span>WAVE DATA UNAVAILABLE</span>
      <h2>Wave Chart is standing down</h2>
      <p>The authoritative Wave Chart V2 contract has not been published. No wave path, barrier probability, volume signal, or attack is inferred in the browser.</p>
      <small>Option and Research modes retain the underlying authoritative forecast.</small>
    </div>
  )
}

function WaveOperatorView({ chart, horizon }: { chart: NonNullable<PredictiveTradeView['waveChart']>; horizon: WaveChartHorizonView }) {
  const wave = chart.wave
  const historyStart = Math.min(-0.5, ...chart.actualHistory.map((point) => point.minute))
  const horizonMinutes = horizon.horizonSeconds / 60
  const nowX = plot.left + (plot.right - plot.left) * 0.43
  const x = (minute: number) => minute <= 0
    ? plot.left + ((minute - historyStart) / Math.max(0.01, -historyStart)) * (nowX - plot.left)
    : nowX + (minute / horizonMinutes) * (plot.right - nowX)
  const actual = downsampleSeries(chart.actualHistory.filter((point) => point.minute >= historyStart), 300)
  const forecast = horizon.forecastPath
  const values = [
    chart.currentPrice,
    ...actual.map((point) => point.price),
    ...forecast.flatMap((point) => [point.p10, point.p90]),
    ...(horizon.targetLevel === null ? [] : [horizon.targetLevel]),
    ...(horizon.adverseLevel === null ? [] : [horizon.adverseLevel]),
    ...(wave?.expectedPeakPrice === null || wave?.expectedPeakPrice === undefined ? [] : [wave.expectedPeakPrice]),
    ...chart.oiZones.flatMap((zone) => [zone.lowerPrice, zone.upperPrice]),
  ]
  const low = Math.min(...values)
  const high = Math.max(...values)
  const padding = Math.max(chart.currentPrice * 0.0004, (high - low) * 0.09, 0.02)
  const y = linearScale(low - padding, high + padding, plot.bottom, plot.top)
  const path = (key: 'p10' | 'p25' | 'p50' | 'p75' | 'p90') => forecast.map((point) => ({ x: x(point.minute), y: y(point[key]) }))
  const actualPath = actual.map((point) => ({ x: x(point.minute), y: y(point.price) }))
  const maximumVolume = Math.max(1, ...chart.volumeHistory.map((point) => point.volume))
  const priceTicks = Array.from({ length: 5 }, (_, index) => low - padding + ((high - low + 2 * padding) * index) / 4)
  const direction = wave?.direction ?? (horizon.probabilityUp >= 0.5 ? 'UP' : 'DOWN')
  const expectedPeakLabel = direction === 'DOWN' ? 'EXPECTED TROUGH' : 'EXPECTED PEAK'

  return (
    <>
      <div className="wave-chart-summary">
        <div className="wave-symbol"><span>{chart.symbol}</span><strong>{money(chart.currentPrice)}</strong><small>{new Date(chart.observedAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' })}</small></div>
        <SummaryMetric label="Wave" value={stateLabel(wave?.state)} tone={direction === 'DOWN' ? 'down' : direction === 'UP' ? 'up' : ''} />
        <SummaryMetric label="Age" value={secondsLabel(wave?.waveAgeSeconds)} />
        <SummaryMetric label="Continuation" value={percent(horizon.continuationProbability)} tone="up" />
        <SummaryMetric label="Remaining" value={bps(wave?.expectedRemainingMfeBps)} tone="up" />
        <SummaryMetric label={direction === 'DOWN' ? 'Trough' : 'Peak'} value={secondsLabel(wave?.expectedRemainingSeconds)} />
      </div>

      <div className="wave-chart-main">
        <div className="wave-svg-wrap">
          <svg className="wave-chart-svg" viewBox={`0 0 ${width} ${height}`} role="img" aria-label={`${chart.symbol} actual price and ${horizonSecondsLabel(horizon.horizonSeconds)} Wave forecast`}>
            <defs>
              <linearGradient id="waveOuter" x1="0" y1="0" x2="1" y2="0"><stop stopColor="var(--blue)" stopOpacity=".06"/><stop offset="1" stopColor="var(--blue)" stopOpacity=".16"/></linearGradient>
              <linearGradient id="waveInner" x1="0" y1="0" x2="1" y2="0"><stop stopColor="var(--green)" stopOpacity=".08"/><stop offset="1" stopColor="var(--green)" stopOpacity=".20"/></linearGradient>
            </defs>
            {priceTicks.map((tick) => <g key={tick}><line className="wave-grid" x1={plot.left} x2={plot.right} y1={y(tick)} y2={y(tick)} /><text className="wave-axis" x={plot.left - 10} y={y(tick) + 4} textAnchor="end">{tick.toFixed(2)}</text></g>)}
            <rect className="wave-future-field" x={nowX} y={plot.top} width={plot.right - nowX} height={plot.bottom - plot.top} />
            {chart.oiZones.map((zone) => <g key={`${zone.side}-${zone.lowerPrice}`}><rect className={`wave-oi-zone ${zone.side.toLowerCase()}`} x={plot.left} y={y(zone.upperPrice)} width={plot.right - plot.left} height={Math.max(2, y(zone.lowerPrice) - y(zone.upperPrice))} /><text className="wave-oi-label" x={plot.right - 5} y={y((zone.lowerPrice + zone.upperPrice) / 2) - 4} textAnchor="end">{zone.label}</text></g>)}
            <path className="wave-band outer" d={areaPath(path('p90'), path('p10'))} />
            <path className="wave-band inner" d={areaPath(path('p75'), path('p25'))} />
            {horizon.targetLevel !== null && <BarrierLine kind="target" label="TARGET" value={horizon.targetLevel} y={y(horizon.targetLevel)} />}
            {horizon.adverseLevel !== null && <BarrierLine kind="adverse" label="ADVERSE" value={horizon.adverseLevel} y={y(horizon.adverseLevel)} />}
            <path className="wave-actual-path" d={linePath(actualPath)} />
            <path className="wave-median-path" d={linePath(path('p50'))} />
            <line className="wave-now-line" x1={nowX} x2={nowX} y1={plot.top} y2={volume.bottom} />
            <text className="wave-section-label" x={(plot.left + nowX) / 2} y={18} textAnchor="middle">ACTUAL</text>
            <text className="wave-section-label" x={(nowX + plot.right) / 2} y={18} textAnchor="middle">FORECAST</text>
            <text className="wave-now-label" x={nowX} y={volume.bottom + 17} textAnchor="middle">NOW</text>
            {actualPath.length > 0 && <circle className="wave-now-dot" cx={actualPath.at(-1)?.x} cy={actualPath.at(-1)?.y} r="4" />}
            {wave?.expectedPeakMinute !== null && wave?.expectedPeakMinute !== undefined && wave.expectedPeakPrice !== null && (
              <g className="wave-peak"><line x1={x(Math.min(wave.expectedPeakMinute, horizonMinutes))} x2={x(Math.min(wave.expectedPeakMinute, horizonMinutes))} y1={y(wave.expectedPeakPrice)} y2={plot.bottom} /><circle cx={x(Math.min(wave.expectedPeakMinute, horizonMinutes))} cy={y(wave.expectedPeakPrice)} r="5"/><text x={x(Math.min(wave.expectedPeakMinute, horizonMinutes)) + 8} y={y(wave.expectedPeakPrice) - 9}>{expectedPeakLabel} · {money(wave.expectedPeakPrice)}</text></g>
            )}
            <line className="wave-volume-baseline" x1={plot.left} x2={nowX} y1={volume.bottom} y2={volume.bottom} />
            {chart.volumeHistory.filter((point) => point.minute >= historyStart).map((point, index, points) => {
              const nextX = points[index + 1] ? x(points[index + 1].minute) : nowX
              const barWidth = Math.max(1, Math.min(7, nextX - x(point.minute) - 1))
              const barHeight = (point.volume / maximumVolume) * (volume.bottom - volume.top)
              const emphasis = point.relativeVolume >= 1.5 ? 'hot' : point.relativeVolume >= 1 ? 'elevated' : ''
              return <rect key={`${point.minute}-${index}`} className={`wave-volume-bar ${emphasis}`} x={x(point.minute)} y={volume.bottom - barHeight} width={barWidth} height={barHeight} />
            })}
            <text className="wave-volume-label" x={plot.left} y={volume.top - 7}>REAL VOLUME</text>
          </svg>
        </div>
        <aside className="wave-chart-rail">
          <RailBlock label="Direction bias"><strong className={direction === 'DOWN' ? 'down' : 'up'}>{direction === 'UP' ? '↗' : direction === 'DOWN' ? '↘' : '—'} {direction}</strong><small>{percent(wave?.confidence ?? horizon.directionAgreement)} confidence</small></RailBlock>
          <RailBlock label="Wave state"><strong>{stateLabel(wave?.state)}</strong><small>{wave?.quality ? `${wave.quality} quality` : 'Forecast-only context'}</small></RailBlock>
          <RailBlock label="Key levels"><Level label="Target" value={horizon.targetLevel} /><Level label="Adverse" value={horizon.adverseLevel} /><Level label="P50" value={forecast.at(-1)?.p50 ?? null} /></RailBlock>
          <RailBlock label="Barrier race"><Probability label="Target first" value={horizon.probabilityTargetFirst} tone="up" /><Probability label="Adverse first" value={horizon.probabilityAdverseFirst} tone="down" /><Probability label="Neither" value={horizon.probabilityNeither} /></RailBlock>
          <RailBlock label="Top open interest">
            {chart.oiZones.length === 0
              ? <small>Awaiting option summaries</small>
              : [...chart.oiZones].sort((left, right) => right.openInterest - left.openInterest).map((zone) => (
                <div className="wave-rail-row" key={`${zone.side}-${zone.expiration}-${zone.lowerPrice}`}>
                  <small>{zone.side} · {money((zone.lowerPrice + zone.upperPrice) / 2)}</small>
                  <b>{zone.openInterest.toLocaleString()}</b>
                </div>
              ))}
          </RailBlock>
        </aside>
      </div>

      <div className="wave-lifecycle" aria-label="Wave lifecycle">
        {['IGNITION', 'EXPANSION', 'CONTINUATION', 'EXHAUSTION'].map((stage, index) => {
          const current = lifecycleIndex(wave?.state)
          return <div key={stage} className={index === current ? 'active' : index < current ? 'complete' : ''}><i /> <span>{stage}</span></div>
        })}
      </div>
      <AttackCard attack={chart.selectedAttack} />
      <footer className="wave-chart-footnote"><span>Observed volume only · no future volume is implied</span><span>Core P25–P75 · outer P10–P90</span><span>{chart.authority}</span></footer>
    </>
  )
}

function SummaryMetric({ label, value, tone = '' }: { label: string; value: string; tone?: string }) {
  return <div className={`wave-summary-metric ${tone}`}><span>{label}</span><strong>{value}</strong></div>
}

function RailBlock({ label, children }: { label: string; children: ReactNode }) {
  return <section><span>{label}</span>{children}</section>
}

function Level({ label, value }: { label: string; value: number | null }) {
  return <div className="wave-rail-row"><small>{label}</small><b>{value === null ? '—' : money(value)}</b></div>
}

function Probability({ label, value, tone = '' }: { label: string; value: number | null; tone?: string }) {
  return <div className={`wave-rail-row ${tone}`}><small>{label}</small><b>{percent(value)}</b></div>
}

function BarrierLine({ kind, label, value, y }: { kind: string; label: string; value: number; y: number }) {
  return <g className={`wave-barrier ${kind}`}><line x1={plot.left} x2={plot.right} y1={y} y2={y}/><text x={plot.right - 5} y={y - 5} textAnchor="end">{label} {money(value)}</text></g>
}

function AttackCard({ attack }: { attack: NonNullable<PredictiveTradeView['waveChart']>['selectedAttack'] }) {
  if (!attack) return <div className="wave-attack-card unavailable"><div><span>Selected attack</span><strong>NO AUTHORITATIVE ATTACK</strong></div><p>The magazine has not published an eligible expression for this view.</p></div>
  const legs = attack.legs.map((leg) => `${leg.action} ${leg.strike.toFixed(1)} ${leg.side}`).join(' · ')
  return (
    <div className="wave-attack-card">
      <div><span>Selected attack</span><strong>{attack.kind.replaceAll('_', ' ')}</strong><small>{legs} · {attack.expiration}</small></div>
      <SummaryMetric label="Directional edge" value={percent((attack.probabilityTarget ?? 0) - (attack.probabilityStop ?? 0))} />
      <SummaryMetric label="Expected P&L" value={signedMoney(attack.expectedPnl)} tone={attack.expectedPnl >= 0 ? 'up' : 'down'} />
      <SummaryMetric label="EV / risk" value={percent(attack.expectedReturnOnRisk)} tone={attack.expectedReturnOnRisk >= 0 ? 'up' : 'down'} />
      <SummaryMetric label="Max risk" value={money(attack.maxLoss)} />
      <SummaryMetric label="Liquidity" value={`${attack.liquidityScore.toFixed(0)}/100`} />
    </div>
  )
}

function horizonView(view: PredictiveTradeView, horizon: WaveChartHorizonView): PredictiveTradeView {
  return { ...view, horizonMinutes: horizon.horizonSeconds / 60, forecast: horizon.forecastPath, modelUpProbability: horizon.probabilityUp, confidence: horizon.directionAgreement }
}

function lifecycleIndex(state?: string): number {
  if (!state) return -1
  if (state.includes('IGNITION')) return 0
  if (state.includes('EXPANSION')) return 1
  if (state.includes('CONTINUATION')) return 2
  if (state.includes('EXHAUSTION') || state.includes('REVERSAL') || state === 'TERMINATED') return 3
  return -1
}

function stateLabel(state?: string): string {
  return state ? state.replaceAll('_', ' ') : 'FORECAST ONLY'
}

function percent(value: number | null | undefined): string {
  return value === null || value === undefined ? '—' : `${(value * 100).toFixed(0)}%`
}

function bps(value: number | null | undefined): string {
  return value === null || value === undefined ? '—' : `${(value / 100).toFixed(2)}%`
}

function secondsLabel(value: number | null | undefined): string {
  if (value === null || value === undefined) return '—'
  if (value < 60) return `${value}s`
  return `${Math.floor(value / 60)}m ${value % 60}s`
}

function money(value: number): string {
  return `$${value.toFixed(2)}`
}

function signedMoney(value: number): string {
  return `${value >= 0 ? '+' : '−'}$${Math.abs(value).toFixed(2)}`
}

function horizonSecondsLabel(seconds: number): string {
  return `${seconds / 60}-minute`
}
