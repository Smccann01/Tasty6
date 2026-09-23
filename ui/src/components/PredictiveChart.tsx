import { useLayoutEffect, useRef, useState } from 'react'
import type { PointerEvent as ReactPointerEvent } from 'react'
import type { ContractView, OptionReferenceView, PnlForecastPoint, PositionView, PredictiveTradeView } from '../domain/view'
import { isScenarioEvaluatedAuthority, optionReferencePairs } from '../domain/contractPairs'
import { areaPath, downsampleSeries, linePath, linearScale } from '../chart/geometry'
import { PositionMaturity } from './PositionMaturity'

interface PredictiveChartProps {
  view: PredictiveTradeView
  callContract?: ContractView
  putContract?: ContractView
  callReference?: OptionReferenceView
  putReference?: OptionReferenceView
  position?: PositionView
  onPause: () => void
  onResume: () => void
}

const width = 1400
const height = 320
const margin = { top: 34, right: 76, bottom: 48, left: 66 }
const historyWindows = [1, 2, 5, 10] as const
const priceZoomLevels = [0.25, 0.5, 1, 1.5] as const
const priceZoomLabels = ['Tight', 'Near', 'Fit', 'Wide'] as const

const chartViewPrefs = {
  historyWindowIndex: 1,
  priceZoomIndex: 2,
}

export function PredictiveChart({
  view,
  callContract: comparisonCall,
  putContract: comparisonPut,
  callReference: comparisonCallReference,
  putReference: comparisonPutReference,
  position,
  onPause,
  onResume,
}: PredictiveChartProps) {
  const [historyWindowIndex, setHistoryWindowIndex] = useState(chartViewPrefs.historyWindowIndex)
  const [priceZoomIndex, setPriceZoomIndex] = useState(chartViewPrefs.priceZoomIndex)
  const [priceViewport, setPriceViewport] = useState<{ center: number; range: number } | null>(
    chartViewPrefs.priceZoomIndex < 2 ? { center: view.underlyingPrice, range: lockedPriceRange(view.underlyingPrice, chartViewPrefs.priceZoomIndex) } : null,
  )
  const [isPanningPrice, setIsPanningPrice] = useState(false)
  const priceDrag = useRef<{ pointerId: number; startY: number; center: number } | null>(null)
  const historyWindowMinutes = historyWindows[historyWindowIndex] ?? 2
  const priceZoomLevel = priceZoomLevels[priceZoomIndex] ?? 0.5
  // A selected managed position owns the chart. Mixing its legs and realized risk path with an
  // unrelated auto-scanned call/put pair would imply a relationship that does not exist.
  const callContract = position ? undefined : comparisonCall
  const putContract = position ? undefined : comparisonPut
  const hasPrediction = view.forecast.length > 0 && view.horizonMinutes !== null
  const optionChain = view.optionChain ?? []
  const fallbackReferencePair = optionReferencePairs(optionChain, view.underlyingPrice)[0]
  const callReference = position || callContract ? undefined : comparisonCallReference ?? fallbackReferencePair?.call
  const putReference = position || putContract ? undefined : comparisonPutReference ?? fallbackReferencePair?.put
  const strikeTouchLabel = (strike: number) => {
    const crossing = view.tastycast?.strikeMap?.find((item) => Math.abs(item.strike - strike) <= 0.001)
    const probability = crossing?.probabilities.find((item) => item.horizonSeconds === (view.horizonMinutes ?? 5) * 60)?.probabilityTouch
    return probability === undefined ? '' : ` · TOUCH ${(probability * 100).toFixed(0)}%`
  }
  const capturedStrikeCount = groupReferenceStrikes(optionChain).length
  const hasReferencePair = callReference !== undefined && putReference !== undefined
  const regularOptionSessionClosed = view.marketState?.toLocaleLowerCase().includes('regular closed') ?? false
  const hasOptionPaths = hasPrediction
    && callContract !== undefined
    && putContract !== undefined
    && callContract.scenarioSetId === putContract.scenarioSetId
    && isScenarioEvaluatedAuthority(callContract.authorityLevel)
    && isScenarioEvaluatedAuthority(putContract.authorityLevel)
    && callContract.pnlForecast.length > 0
    && putContract.pnlForecast.length > 0
  const earliestActualMinute = Math.min(0, ...view.actual.map((point) => point.minute))
  // Show the selected amount of real history. During startup, zoom to the history
  // that actually exists instead of reserving a blank region.
  const historyStart = Math.max(-historyWindowMinutes, Math.min(-0.5, earliestActualMinute))
  const visibleActual = downsampleSeries(
    view.actual.filter((point) => point.minute >= historyStart),
    320,
  )
  const fitValues = [
    view.underlyingPrice,
    ...visibleActual.map((point) => point.price),
    ...view.forecast.flatMap((point) => [point.p10, point.p90]),
    ...(callReference ? [callReference.strike] : []),
    ...(putReference ? [putReference.strike] : []),
    ...(callContract ? [callContract.strike, callContract.breakeven] : []),
    ...(putContract ? [putContract.strike, putContract.breakeven] : []),
    ...(position?.legs ?? []).map((leg) => leg.strike),
    ...(position?.markHistory ?? []).flatMap((mark) => mark.underlyingPrice === null ? [] : [mark.underlyingPrice]),
  ]
  const focusValues = [
    view.underlyingPrice,
    ...visibleActual.map((point) => point.price),
    ...(callReference ? [callReference.strike] : []),
    ...(putReference ? [putReference.strike] : []),
    ...(callContract ? [callContract.strike, callContract.breakeven] : []),
    ...(putContract ? [putContract.strike, putContract.breakeven] : []),
    ...(position?.legs ?? []).map((leg) => leg.strike),
  ]
  const rawMin = Math.min(...fitValues)
  const rawMax = Math.max(...fitValues)
  const rawSpan = Math.max(0.01, rawMax - rawMin)
  const fitPadding = Math.max(0.05, rawSpan * 0.06)
  const fitMin = rawMin - fitPadding
  const fitMax = rawMax + fitPadding
  const focusMin = Math.min(...focusValues)
  const focusMax = Math.max(...focusValues)
  const focusCenter = (focusMin + focusMax) / 2
  const fitCenter = (fitMin + fitMax) / 2
  const minimumCentRange = Math.max(0.2, view.underlyingPrice * 0.002)
  const defaultEssentialRange = Math.max(minimumCentRange, (focusMax - focusMin) * 1.12)
  const requestedRange = Math.max(minimumCentRange, (fitMax - fitMin) * priceZoomLevel)
  const automaticVisibleRange = priceZoomIndex === 1 ? Math.max(requestedRange, defaultEssentialRange) : requestedRange
  const automaticPriceCenter = priceZoomIndex === 0
    ? view.underlyingPrice
    : priceZoomIndex === 1
      ? focusCenter
      : fitCenter
  const visibleRange = priceViewport?.range ?? automaticVisibleRange
  const priceCenter = priceViewport?.center ?? automaticPriceCenter
  const min = priceCenter - visibleRange / 2
  const max = priceCenter + visibleRange / 2
  const horizon = view.horizonMinutes ?? 15
  const x = linearScale(historyStart, horizon, margin.left, width - margin.right)
  const priceY = linearScale(min, max, height - margin.bottom, margin.top)
  const actual = visibleActual
    .map((point) => ({ x: x(point.minute), y: priceY(point.price) }))
  const underlyingP50 = view.forecast.map((point) => ({ x: x(point.minute), y: priceY(point.p50) }))
  const underlyingP90 = view.forecast.map((point) => ({ x: x(point.minute), y: priceY(point.p90) }))
  const underlyingP10 = view.forecast.map((point) => ({ x: x(point.minute), y: priceY(point.p10) }))
  const underlyingP75 = view.forecast.map((point) => ({ x: x(point.minute), y: priceY(point.p75) }))
  const underlyingP25 = view.forecast.map((point) => ({ x: x(point.minute), y: priceY(point.p25) }))
  const targetReturn = positionThresholdReturn(position?.targetValue, position?.maxLoss)
  const stopReturn = positionThresholdReturn(position?.stopValue, position?.maxLoss)
  const positionReturnValues = position
    ? [
        position.returnOnRisk,
        targetReturn,
        stopReturn,
        ...(position.markHistory ?? []).map((mark) => mark.returnOnRisk),
      ].filter((value): value is number => value !== null && value !== undefined)
    : []
  const showPnlAxis = hasOptionPaths || positionReturnValues.length > 0
  const pnlValues = [
    0,
    ...(hasOptionPaths ? callContract.pnlForecast.flatMap((point) => [point.p10, point.p90]) : []),
    ...(hasOptionPaths ? putContract.pnlForecast.flatMap((point) => [point.p10, point.p90]) : []),
    ...positionReturnValues,
  ]
  const pnlRawMin = Math.min(...pnlValues)
  const pnlRawMax = Math.max(...pnlValues)
  const pnlPadding = Math.max(0.05, (pnlRawMax - pnlRawMin) * 0.1)
  const pnlMin = pnlRawMin - pnlPadding
  const pnlMax = pnlRawMax + pnlPadding
  const pnlY = linearScale(pnlMin, pnlMax, height - margin.bottom, margin.top)
  const callPnl = callContract ? mapPnl(callContract.pnlForecast, x, pnlY) : null
  const putPnl = putContract ? mapPnl(putContract.pnlForecast, x, pnlY) : null
  const nowX = x(0)
  const positionPnl = position ? positionPnlPath(position, view, historyStart, x, pnlY) : []
  const positionEntryX = position ? x(positionEntryMinute(position, view, historyStart)) : nowX
  const callBreakevenY = callContract ? priceY(callContract.breakeven) : 0
  const putBreakevenY = putContract ? priceY(putContract.breakeven) : 0
  const priceGridValues = Array.from({ length: 5 }, (_, index) => min + ((max - min) * index) / 4)
  const priceGridStep = visibleRange / 4
  const pnlGridValues = Array.from({ length: 5 }, (_, index) => pnlMin + ((pnlMax - pnlMin) * index) / 4)

  const priceRangeFor = (index: number) => {
    if (index < 2) return lockedPriceRange(view.underlyingPrice, index)
    const level = priceZoomLevels[index] ?? 1
    const range = Math.max(minimumCentRange, (fitMax - fitMin) * level)
    return index === 1 ? Math.max(range, defaultEssentialRange) : range
  }

  const rememberPrefs = (history: number, zoom: number) => {
    chartViewPrefs.historyWindowIndex = history
    chartViewPrefs.priceZoomIndex = zoom
  }
  const changePriceZoom = (nextIndex: number) => {
    const bounded = Math.max(0, Math.min(priceZoomLevels.length - 1, nextIndex))
    rememberPrefs(historyWindowIndex, bounded)
    setPriceZoomIndex(bounded)
    if (bounded >= 2) {
      setPriceViewport(null)
      return
    }
    setPriceViewport({
      center: priceViewport?.center ?? view.underlyingPrice,
      range: priceRangeFor(bounded),
    })
  }

  const beginPricePan = (event: ReactPointerEvent<SVGSVGElement>) => {
    if (priceZoomIndex >= 2 || event.button !== 0) return
    event.currentTarget.setPointerCapture?.(event.pointerId)
    priceDrag.current = { pointerId: event.pointerId, startY: event.clientY, center: priceCenter }
    setPriceViewport({ center: priceCenter, range: visibleRange })
    setIsPanningPrice(true)
  }

  const continuePricePan = (event: ReactPointerEvent<SVGSVGElement>) => {
    const drag = priceDrag.current
    if (!drag || drag.pointerId !== event.pointerId) return
    const chartPixels = Math.max(1, event.currentTarget.getBoundingClientRect().height)
    const nextCenter = drag.center + ((event.clientY - drag.startY) / chartPixels) * visibleRange
    setPriceViewport((current) => ({ center: nextCenter, range: current?.range ?? visibleRange }))
  }

  const endPricePan = (event: ReactPointerEvent<SVGSVGElement>) => {
    if (priceDrag.current?.pointerId !== event.pointerId) return
    if (event.currentTarget.hasPointerCapture?.(event.pointerId)) event.currentTarget.releasePointerCapture?.(event.pointerId)
    priceDrag.current = null
    setIsPanningPrice(false)
  }

  return (
    <section
      className="chart-panel panel"
      aria-label="Dual-side predictive path and option profitability lab"
      onMouseEnter={onPause}
      onMouseLeave={onResume}
    >
      <div className="panel-heading chart-heading">
        <div>
          <p className="eyebrow">Predictive Path / Call + Put Lab</p>
          <h2>{callContract && putContract
            ? `${view.symbol} · ${callContract.strike.toFixed(1)} Call / ${putContract.strike.toFixed(1)} Put`
            : position
              ? `${view.symbol} · Open Trade Maturity`
            : hasReferencePair
              ? `${view.symbol} · ${callReference.strike.toFixed(1)} Call / ${putReference.strike.toFixed(1)} Put · Reference Pair`
            : hasPrediction
              ? `${view.symbol} Underlying Forecast`
              : `${view.symbol} Recorded Market Path`}</h2>
        </div>
        <div className="chart-heading-tools">
          <div className="chart-legend" aria-label="Chart legend">
            <span><i className="legend-line actual" /> actual</span>
            {hasPrediction && <span><i className="legend-line market-forecast" /> underlying forecast</span>}
            {hasOptionPaths && <span><i className="legend-line call-pnl" /> call P&amp;L</span>}
            {hasOptionPaths && <span><i className="legend-line put-pnl" /> put P&amp;L</span>}
            {hasReferencePair && !hasOptionPaths && <span><i className="legend-line call-pnl" /> call strike</span>}
            {hasReferencePair && !hasOptionPaths && <span><i className="legend-line put-pnl" /> put strike</span>}
            {position && <span><i className="legend-line open-position" /> open trade</span>}
          </div>
          <div className="chart-zoom-groups">
            <div className="chart-zoom" aria-label="Chart price zoom">
              <button
                type="button"
                aria-label="Zoom out chart price"
                disabled={priceZoomIndex === priceZoomLevels.length - 1}
                onClick={() => changePriceZoom(priceZoomIndex + 1)}
              >−</button>
              <button
                type="button"
                className="chart-zoom-label"
                aria-label="Reset chart price zoom to fit"
                title="Reset price scale to full forecast"
                onClick={() => changePriceZoom(2)}
              >Price {priceZoomLabels[priceZoomIndex]}</button>
              <button
                type="button"
                aria-label="Zoom in chart price"
                disabled={priceZoomIndex === 0}
                onClick={() => changePriceZoom(priceZoomIndex - 1)}
              >+</button>
            </div>
            <div className="chart-zoom" aria-label="Chart history zoom">
              <button
                type="button"
                aria-label="Zoom out chart history"
                disabled={historyWindowIndex === historyWindows.length - 1}
                onClick={() => setHistoryWindowIndex((current) => {
                  const next = Math.min(historyWindows.length - 1, current + 1)
                  rememberPrefs(next, priceZoomIndex)
                  return next
                })}
              >−</button>
              <span>Past {historyWindowMinutes}m</span>
              <button
                type="button"
                aria-label="Zoom in chart history"
                disabled={historyWindowIndex === 0}
                onClick={() => setHistoryWindowIndex((current) => {
                  const next = Math.max(0, current - 1)
                  rememberPrefs(next, priceZoomIndex)
                  return next
                })}
              >+</button>
            </div>
          </div>
        </div>
      </div>
      {position && <PositionMaturity view={view} position={position} />}
      {hasPrediction && hasReferencePair && !hasOptionPaths && !position && (
        <p className="chart-status" role="status">
          {regularOptionSessionClosed ? 'OPTION MARKET CLOSED' : 'OPTION P&L FANS AWAITING AUTHORITY'}
          <small>
            {regularOptionSessionClosed
              ? 'Dual call + put fans resume with fresh regular-session quotes and Greeks'
              : 'Reference-only pair · awaiting one shared fresh ScenarioSet'}
          </small>
        </p>
      )}
      {hasPrediction && !hasOptionPaths && capturedStrikeCount === 0 && !position && (
        <p className="chart-status" role="status">
          OPTION STRIKES NOT RECORDED
          <small>This snapshot contains an underlying forecast only</small>
        </p>
      )}
      <svg
        className={`predictive-chart ${priceZoomIndex < 2 ? 'price-pan-enabled' : ''} ${isPanningPrice ? 'price-panning' : ''}`}
        viewBox={`0 0 ${width} ${height}`}
        onPointerDown={beginPricePan}
        onPointerMove={continuePricePan}
        onPointerUp={endPricePan}
        onPointerCancel={endPricePan}
        role="img"
        aria-label={position
          ? `${view.symbol} market forecast with selected open trade performance and exit thresholds`
          : hasOptionPaths
          ? `${view.symbol} underlying forecast with separate call and put profitability distributions`
          : hasPrediction
            ? `${view.symbol} market history with unvalidated underlying forecast`
            : `${view.symbol} market history`}
      >
        <defs>
          <linearGradient id="underlyingOuterCone" x1="0" x2="1">
            <stop offset="0" stopColor="#8a98a8" stopOpacity="0.10" />
            <stop offset="1" stopColor="#8a98a8" stopOpacity="0.22" />
          </linearGradient>
          <linearGradient id="underlyingInnerCone" x1="0" x2="1">
            <stop offset="0" stopColor="#b7c1cc" stopOpacity="0.10" />
            <stop offset="1" stopColor="#b7c1cc" stopOpacity="0.18" />
          </linearGradient>
          <linearGradient id="callPnlFan" x1="0" x2="1">
            <stop offset="0" stopColor="#4bd297" stopOpacity="0.04" />
            <stop offset="1" stopColor="#4bd297" stopOpacity="0.24" />
          </linearGradient>
          <linearGradient id="putPnlFan" x1="0" x2="1">
            <stop offset="0" stopColor="#ad79ff" stopOpacity="0.04" />
            <stop offset="1" stopColor="#ad79ff" stopOpacity="0.24" />
          </linearGradient>
          <linearGradient id="callProfitZone" x1="0" x2="0" y1="0" y2="1">
            <stop offset="0" stopColor="#4bd297" stopOpacity="0.08" />
            <stop offset="1" stopColor="#4bd297" stopOpacity="0.01" />
          </linearGradient>
          <linearGradient id="putProfitZone" x1="0" x2="0" y1="0" y2="1">
            <stop offset="0" stopColor="#ad79ff" stopOpacity="0.01" />
            <stop offset="1" stopColor="#ad79ff" stopOpacity="0.08" />
          </linearGradient>
        </defs>

        {callContract && <rect x={nowX} y={margin.top} width={width - margin.right - nowX} height={Math.max(0, callBreakevenY - margin.top)} fill="url(#callProfitZone)" />}
        {putContract && <rect x={nowX} y={putBreakevenY} width={width - margin.right - nowX} height={Math.max(0, height - margin.bottom - putBreakevenY)} fill="url(#putProfitZone)" />}
        {priceGridValues.map((value) => (
          <g key={value}>
            <line className="grid-line" x1={margin.left} x2={width - margin.right} y1={priceY(value)} y2={priceY(value)} />
            <text className="axis-label" x={margin.left - 12} y={priceY(value) + 4} textAnchor="end">{formatPriceAxis(value, priceGridStep)}</text>
          </g>
        ))}
        {showPnlAxis && pnlGridValues.map((value) => (
          <text key={value} className="axis-label pnl-axis" x={width - margin.right + 10} y={pnlY(value) + 4}>{formatPnl(value)}</text>
        ))}
        {showPnlAxis && <text className="axis-title pnl-axis" transform={`translate(${width - 10} ${height / 2}) rotate(-90)`} textAnchor="middle">TRADE RETURN / RISK</text>}

        {hasPrediction && <AnimatedAreaPath className="cone underlying outer" upper={underlyingP90} lower={underlyingP10} />}
        {hasPrediction && <AnimatedAreaPath className="cone underlying inner" upper={underlyingP75} lower={underlyingP25} />}
        <AnimatedLinePath className="actual-path" points={actual} durationMs={180} />
        {hasPrediction && <AnimatedLinePath className="underlying-forecast-path" points={underlyingP50} />}
        {hasOptionPaths && callPnl && <AnimatedAreaPath className="pnl-fan call" upper={callPnl.p90} lower={callPnl.p10} />}
        {hasOptionPaths && putPnl && <AnimatedAreaPath className="pnl-fan put" upper={putPnl.p90} lower={putPnl.p10} />}
        {hasOptionPaths && callPnl && <AnimatedAreaPath className="pnl-fan call inner" upper={callPnl.p75} lower={callPnl.p25} />}
        {hasOptionPaths && putPnl && <AnimatedAreaPath className="pnl-fan put inner" upper={putPnl.p75} lower={putPnl.p25} />}
        {hasOptionPaths && callPnl && <AnimatedLinePath className="pnl-path call" points={callPnl.p50} />}
        {hasOptionPaths && putPnl && <AnimatedLinePath className="pnl-path put" points={putPnl.p50} />}
        {position && targetReturn !== null && <line className="position-threshold target" x1={positionEntryX} x2={width - margin.right} y1={pnlY(targetReturn)} y2={pnlY(targetReturn)} />}
        {position && stopReturn !== null && <line className="position-threshold stop" x1={positionEntryX} x2={width - margin.right} y1={pnlY(stopReturn)} y2={pnlY(stopReturn)} />}
        {positionPnl.length > 1 && <AnimatedLinePath className="position-pnl-path" points={positionPnl} />}
        {position && positionPnl.length > 0 && <circle className="position-entry-dot" cx={positionPnl[0].x} cy={positionPnl[0].y} r="4" />}
        {position && position.returnOnRisk !== null && <circle className="position-current-dot" cx={nowX} cy={pnlY(position.returnOnRisk)} r="6" />}

        <line className="now-line" x1={nowX} x2={nowX} y1={margin.top} y2={height - margin.bottom} />
        {callReference && !callContract && <g className="reference-strike call">
          <line x1={nowX} x2={width - margin.right} y1={priceY(callReference.strike)} y2={priceY(callReference.strike)} />
          <text x={width - margin.right - 4} y={priceY(callReference.strike) - 7} textAnchor="end">CALL K {callReference.strike.toFixed(2)}{strikeTouchLabel(callReference.strike)}</text>
        </g>}
        {putReference && !putContract && <g className="reference-strike put">
          <line x1={nowX} x2={width - margin.right} y1={priceY(putReference.strike)} y2={priceY(putReference.strike)} />
          <text x={width - margin.right - 4} y={priceY(putReference.strike) + 14} textAnchor="end">PUT K {putReference.strike.toFixed(2)}{strikeTouchLabel(putReference.strike)}</text>
        </g>}
        {callContract && <line className="contract-line call strike" x1={nowX} x2={width - margin.right} y1={priceY(callContract.strike)} y2={priceY(callContract.strike)} />}
        {callContract && <line className="contract-line call breakeven" x1={nowX} x2={width - margin.right} y1={callBreakevenY} y2={callBreakevenY} />}
        {putContract && <line className="contract-line put strike" x1={nowX} x2={width - margin.right} y1={priceY(putContract.strike)} y2={priceY(putContract.strike)} />}
        {putContract && <line className="contract-line put breakeven" x1={nowX} x2={width - margin.right} y1={putBreakevenY} y2={putBreakevenY} />}
        {(position?.legs ?? []).map((leg) => (
          <g key={`${position?.positionId}:${leg.contractId}`} className={`position-leg ${leg.action.toLowerCase()}`}>
            <line x1={positionEntryX} x2={width - margin.right} y1={priceY(leg.strike)} y2={priceY(leg.strike)} />
            <text x={positionEntryX + 6} y={priceY(leg.strike) - 6}>{leg.action} {leg.strike.toFixed(1)}{leg.side === 'CALL' ? 'C' : 'P'}</text>
          </g>
        ))}
        <circle className="now-dot" cx={nowX} cy={priceY(view.underlyingPrice)} r="5" />
        <text className="now-label" x={nowX + 10} y={priceY(view.underlyingPrice) - 10}>${view.underlyingPrice.toFixed(2)}</text>
        {callContract && <text className="contract-label call" x={width - margin.right - 4} y={priceY(callContract.strike) - 7} textAnchor="end">CALL K {callContract.strike.toFixed(2)}{strikeTouchLabel(callContract.strike)}</text>}
        {callContract && <text className="contract-label call muted" x={width - margin.right - 4} y={callBreakevenY - 7} textAnchor="end">CALL BE {callContract.breakeven.toFixed(2)}</text>}
        {putContract && <text className="contract-label put" x={width - margin.right - 4} y={priceY(putContract.strike) + 14} textAnchor="end">PUT K {putContract.strike.toFixed(2)}{strikeTouchLabel(putContract.strike)}</text>}
        {putContract && <text className="contract-label put muted" x={width - margin.right - 4} y={putBreakevenY + 14} textAnchor="end">PUT BE {putContract.breakeven.toFixed(2)}</text>}
        {hasOptionPaths && callPnl && <text className="path-label call" x={width - margin.right - 8} y={separatedPnlLabelY(callPnl.p50.at(-1)?.y, putPnl?.p50.at(-1)?.y, 'call')} textAnchor="end">CALL P&amp;L</text>}
        {hasOptionPaths && putPnl && <text className="path-label put" x={width - margin.right - 8} y={separatedPnlLabelY(callPnl?.p50.at(-1)?.y, putPnl.p50.at(-1)?.y, 'put')} textAnchor="end">PUT P&amp;L</text>}
        {position && targetReturn !== null && <text className="position-threshold-label target" x={width - margin.right - 4} y={pnlY(targetReturn) - 5} textAnchor="end">TARGET {formatPnl(targetReturn)}</text>}
        {position && stopReturn !== null && <text className="position-threshold-label stop" x={width - margin.right - 4} y={pnlY(stopReturn) + 13} textAnchor="end">STOP {formatPnl(stopReturn)}</text>}
        {position && position.returnOnRisk !== null && <text className="position-current-label" x={nowX + 10} y={pnlY(position.returnOnRisk) - 9}>OPEN TRADE {formatPnl(position.returnOnRisk)}</text>}

        <text className="axis-time" x={margin.left} y={height - 16} textAnchor="middle">{formatHistoryStart(historyStart)}</text>
        <text className="axis-time" x={nowX} y={height - 16} textAnchor="middle">NOW</text>
        <text className="axis-time" x={x(Math.min(5, horizon))} y={height - 16} textAnchor="middle">+{Math.min(5, horizon)}m</text>
        <text className="axis-time" x={x(horizon)} y={height - 16} textAnchor="middle">+{horizon}m</text>
        {!hasPrediction && (
          <g className="unavailable-overlay">
            <rect x={nowX + 2} y={margin.top} width={width - margin.right - nowX - 2} height={height - margin.top - margin.bottom} />
            <text x={(nowX + width - margin.right) / 2} y={height / 2 - 8} textAnchor="middle">PREDICTION UNAVAILABLE</text>
            <text className="detail" x={(nowX + width - margin.right) / 2} y={height / 2 + 18} textAnchor="middle">Awaiting Build 4</text>
          </g>
        )}

        {view.provenance.dataState === 'STALE' && (
          <g className="stale-banner">
            <rect x={margin.left} y={margin.top} width={width - margin.left - margin.right} height="26" />
            <text x={width / 2} y={margin.top + 18} textAnchor="middle">DATA STALE — VISUALIZATION PAUSED</text>
          </g>
        )}
      </svg>
      <div className="chart-footnote">
        <span>{hasPrediction ? 'One neutral underlying forecast' : 'Recorded market path'}</span>
        <span>{priceZoomIndex < 2 ? `${priceZoomLabels[priceZoomIndex]} price view locked · drag chart vertically` : `${priceZoomLabels[priceZoomIndex]} price view · auto tracking`}</span>
        <span>{hasOptionPaths
          ? 'Modeled call + put P&L · right axis'
          : regularOptionSessionClosed
            ? 'Option session closed · reference strikes only'
            : 'Awaiting authoritative call + put P&L paths'}</span>
        {position && <span>Selected {position.source} position · after-cost management marks</span>}
        {hasReferencePair && <span>Pair {callReference.strike.toFixed(1)}C / {putReference.strike.toFixed(1)}P · reference only</span>}
        {capturedStrikeCount > 0 && <span>{capturedStrikeCount} captured strike levels</span>}
        {capturedStrikeCount === 0 && <span>Option chain not recorded for {view.symbol}</span>}
        {hasOptionPaths && <span>Breakevens are price references</span>}
        <span>{view.horizonMinutes === null ? 'Forecast unavailable' : `Horizon ${view.horizonMinutes}m`}</span>
      </div>
    </section>
  )
}

function groupReferenceStrikes(references: OptionReferenceView[]) {
  const grouped = new Map<number, Set<string>>()
  for (const reference of references) {
    const sides = grouped.get(reference.strike) ?? new Set<string>()
    sides.add(reference.side === 'CALL' ? 'C' : 'P')
    grouped.set(reference.strike, sides)
  }
  return [...grouped.entries()]
    .map(([strike, sides]) => ({ strike, sides: [...sides].sort() }))
    .sort((left, right) => left.strike - right.strike)
}

function separatedPnlLabelY(callY: number | undefined, putY: number | undefined, side: 'call' | 'put'): number {
  const call = callY ?? 80
  const put = putY ?? 120
  if (Math.abs(call - put) >= 18) return side === 'call' ? call - 8 : put + 14
  return side === 'call' ? Math.min(call, put) - 10 : Math.max(call, put) + 16
}

function mapPnl(points: PnlForecastPoint[], x: (value: number) => number, y: (value: number) => number) {
  return {
    p10: points.map((point) => ({ x: x(point.minute), y: y(point.p10) })),
    p25: points.map((point) => ({ x: x(point.minute), y: y(point.p25) })),
    p50: points.map((point) => ({ x: x(point.minute), y: y(point.p50) })),
    p75: points.map((point) => ({ x: x(point.minute), y: y(point.p75) })),
    p90: points.map((point) => ({ x: x(point.minute), y: y(point.p90) })),
  }
}

function positionThresholdReturn(value: number | null | undefined, maxLoss: number | null | undefined): number | null {
  if (value === null || value === undefined || maxLoss === null || maxLoss === undefined || maxLoss <= 0) return null
  return value / maxLoss
}

function positionEntryMinute(position: PositionView, view: PredictiveTradeView, historyStart: number): number {
  const openedAt = Date.parse(position.openedAt)
  const asOf = Date.parse(position.decisionAt ?? view.decisionTimestamp)
  if (!Number.isFinite(openedAt) || !Number.isFinite(asOf)) return historyStart
  return Math.max(historyStart, Math.min(0, (openedAt - asOf) / 60_000))
}

function positionPnlPath(
  position: PositionView,
  view: PredictiveTradeView,
  historyStart: number,
  x: (value: number) => number,
  y: (value: number) => number,
) {
  const asOf = Date.parse(position.decisionAt ?? view.decisionTimestamp)
  const points = (position.markHistory ?? [])
    .filter((mark) => mark.returnOnRisk !== null)
    .map((mark) => ({
      minute: Math.max(historyStart, Math.min(0, (Date.parse(mark.at) - asOf) / 60_000)),
      value: mark.returnOnRisk as number,
    }))
    .filter((point) => Number.isFinite(point.minute) && Number.isFinite(point.value))
  if (points.length === 0) {
    points.push({ minute: positionEntryMinute(position, view, historyStart), value: 0 })
  }
  if (position.returnOnRisk !== null && points.at(-1)?.minute !== 0) {
    points.push({ minute: 0, value: position.returnOnRisk })
  }
  return points
    .sort((left, right) => left.minute - right.minute)
    .map((point) => ({ x: x(point.minute), y: y(point.value) }))
}

function formatPnl(value: number) {
  const percent = value * 100
  return `${percent > 0 ? '+' : ''}${percent.toFixed(0)}%`
}

function formatHistoryStart(value: number) {
  const precision = Math.abs(value) < 2 ? 1 : 0
  return `${value.toFixed(precision)}m`
}

function formatPriceAxis(value: number, step: number) {
  const precision = step >= 1 ? 0 : step >= 0.01 ? 2 : 3
  return `$${value.toFixed(precision)}`
}

function lockedPriceRange(price: number, index: number) {
  const fraction = index === 0 ? 0.005 : 0.01
  return Math.max(index === 0 ? 0.2 : 0.3, Math.abs(price) * fraction)
}

interface ChartPoint {
  x: number
  y: number
}

function AnimatedLinePath({
  className,
  points,
  durationMs = 300,
}: {
  className: string
  points: ChartPoint[]
  durationMs?: number
}) {
  return <AnimatedSvgPath className={className} values={lineVector(points)} pathFromValues={linePathFromVector} durationMs={durationMs} />
}

function AnimatedAreaPath({
  className,
  upper,
  lower,
  durationMs = 300,
}: {
  className: string
  upper: ChartPoint[]
  lower: ChartPoint[]
  durationMs?: number
}) {
  return <AnimatedSvgPath className={className} values={areaVector(upper, lower)} pathFromValues={areaPathFromVector} durationMs={durationMs} />
}

/**
 * Morphs authoritative SVG geometry without scheduling React renders for each
 * animation frame. The data layer remains bounded at projection frequency;
 * requestAnimationFrame only interpolates presentation coordinates.
 */
function AnimatedSvgPath({
  className,
  values,
  pathFromValues,
  durationMs,
}: {
  className: string
  values: number[]
  pathFromValues: (values: number[]) => string
  durationMs: number
}) {
  const element = useRef<SVGPathElement>(null)
  const rendered = useRef(values)

  useLayoutEffect(() => {
    const path = element.current
    if (!path) return
    const from = rendered.current
    if (from.length !== values.length || durationMs <= 0 || prefersReducedMotion()) {
      rendered.current = values
      path.setAttribute('d', pathFromValues(values))
      return
    }

    let frame = 0
    let cancelled = false
    path.setAttribute('d', pathFromValues(from))
    const startedAt = performance.now()
    const draw = (now: number) => {
      if (cancelled) return
      const progress = Math.min(1, (now - startedAt) / durationMs)
      const eased = 1 - Math.pow(1 - progress, 3)
      const current = values.map((target, index) => (from[index] ?? target) + (target - (from[index] ?? target)) * eased)
      rendered.current = current
      path.setAttribute('d', pathFromValues(current))
      if (progress < 1) frame = requestFrame(draw)
    }
    frame = requestFrame(draw)
    return () => {
      cancelled = true
      cancelFrame(frame)
    }
  }, [durationMs, pathFromValues, values])

  return <path ref={element} className={className} d={pathFromValues(values)} />
}

function lineVector(points: ChartPoint[]): number[] {
  return points.flatMap((point) => [point.x, point.y])
}

function areaVector(upper: ChartPoint[], lower: ChartPoint[]): number[] {
  return [upper.length, ...lineVector(upper), ...lineVector(lower)]
}

function linePathFromVector(values: number[]): string {
  return linePath(vectorPoints(values))
}

function areaPathFromVector(values: number[]): string {
  const upperLength = Math.max(0, Math.round(values[0] ?? 0))
  const coordinates = values.slice(1)
  const upper = vectorPoints(coordinates.slice(0, upperLength * 2))
  const lower = vectorPoints(coordinates.slice(upperLength * 2))
  return areaPath(upper, lower)
}

function vectorPoints(values: number[]): ChartPoint[] {
  const points: ChartPoint[] = []
  for (let index = 0; index + 1 < values.length; index += 2) {
    points.push({ x: values[index] ?? 0, y: values[index + 1] ?? 0 })
  }
  return points
}

function prefersReducedMotion(): boolean {
  return typeof window !== 'undefined'
    && typeof window.matchMedia === 'function'
    && window.matchMedia('(prefers-reduced-motion: reduce)').matches
}

function requestFrame(callback: FrameRequestCallback): number {
  if (typeof requestAnimationFrame === 'function') return requestAnimationFrame(callback)
  return window.setTimeout(() => callback(performance.now()), 16)
}

function cancelFrame(frame: number) {
  if (typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame)
  else window.clearTimeout(frame)
}
