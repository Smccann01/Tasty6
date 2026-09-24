import { useCallback, useDeferredValue, useEffect, useMemo, useReducer, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { authoritativeAdapter, parseAuthoritativeView } from '../adapters/authoritativeAdapter'
import { MoverRail } from '../components/MoverRail'
import { MetricCards } from '../components/MetricCards'
import { PredictiveChart } from '../components/PredictiveChart'
import { StrikeLadder } from '../components/StrikeLadder'
import { AnimatedNumber } from '../components/AnimatedNumber'
import { LiveArmControl } from '../components/LiveArmControl'
import { SpreadLab } from '../components/SpreadLab'
import { OperatingContextControl } from '../components/OperatingContextControl'
import { PositionMonitor } from '../components/PositionMonitor'
import { ResearchDashboard } from '../components/ResearchDashboard'
import { TastyCastPanel } from '../components/TastyCastPanel'
import { ForecastModels, ensembleModelCount } from '../components/ForecastModels'
import { WaveTraderPanel } from '../components/WaveTraderPanel'
import { StrategyRibbon } from '../components/StrategyRibbon'
import { WorkspaceDock } from '../components/WorkspaceDock'
import { DecisionRail } from '../components/DecisionRail'
import { SessionStrip } from '../components/SessionStrip'
import { ThemeToggle } from '../components/ThemeToggle'
import { ForecastAcceptanceBar } from '../components/ForecastAcceptanceBar'
import { Cockpit, CockpitDockHint } from '../components/Cockpit'
import { TickerSearch, searchUniverse } from '../components/TickerSearch'
import { ForecastProposalDialog } from '../components/ForecastProposalDialog'
import { contractPairs, optionReferencePairs } from '../domain/contractPairs'
import { initialScanState, reduceScan } from '../state/scanMachine'
import type { OperatingContextSelection, PositionView, PredictiveTradeView, StrategyOpportunityView } from '../domain/view'

const price = (value: number) => `$${value.toFixed(2)}`

export function App() {
  const [requestedContext, setRequestedContext] = useState<OperatingContextSelection | null>(null)
  const [requestedSymbol, setRequestedSymbol] = useState<string | null>(null)
  const [proposalSymbol, setProposalSymbol] = useState<string | null>(null)
  const [forecastStatus, setForecastStatus] = useState<string | null>(null)
  const source = projectionSource(requestedContext, requestedSymbol)
  const [view, setView] = useState<PredictiveTradeView | null>(null)
  const [error, setError] = useState<string | null>(source.error)
  const lastProjectionDigest = useRef<string | null>(null)
  const viewRef = useRef<PredictiveTradeView | null>(null)

  useEffect(() => {
    if (!source.url) return
    let active = true
    lastProjectionDigest.current = null
    const load = async () => {
      try {
        const loaded = await loadAuthoritativeProjection(source.url as string, requestedSymbol)
        if (!active) return
        if (requestedSymbol && loaded.view.symbol !== requestedSymbol) {
          setForecastStatus(`No published forecast for ${requestedSymbol} in this session`)
          setRequestedSymbol(null)
          return
        }
        setView((current) => samePaintedView(current, loaded.view) ? current : loaded.view)
        viewRef.current = loaded.view
        setError(null)
        if (requestedSymbol) {
          setForecastStatus(loaded.recordedFallback
            ? `Recorded forecast for ${loaded.view.symbol} · no live session view published`
            : null)
        }
      } catch (reason: unknown) {
        if (!active) return
        if (requestedSymbol) {
          // A searched ticker is not authority to invent a forecast. Keep the last healthy
          // view and say the session has not published one.
          setForecastStatus(`No published forecast for ${requestedSymbol} in this session`)
          setRequestedSymbol(null)
          setError(null)
          return
        }
        if (requestedContext) {
          // A context selector is a fail-closed request, not authority to change the
          // running backend. Follow the active producer again when it rejects the
          // request (for example when NORMAL replaces EXTENDED at the open).
          setRequestedContext(null)
          return
        }
        if (viewRef.current) return
        setError(reason instanceof Error ? reason.message : 'Authoritative projection unavailable')
      }
    }
    void load()
    const stream = source.streamUrl && typeof EventSource !== 'undefined'
      ? new EventSource(source.streamUrl)
      : null
    const onProjection = (event: MessageEvent<string>) => {
      if (!active) return
      const digest = event.lastEventId || null
      if (digest && digest === lastProjectionDigest.current) return
      try {
        const loaded = parseAuthoritativeView(JSON.parse(event.data) as unknown)
        if (requestedSymbol && loaded.symbol !== requestedSymbol) return
        lastProjectionDigest.current = digest
        setView((current) => samePaintedView(current, loaded) ? current : loaded)
        viewRef.current = loaded
        setError(null)
        setForecastStatus(null)
      } catch {
        // Keep the last healthy view. A single bad SSE payload is not authority to blank the lab.
      }
    }
    const onStreamFailure = () => {
      // EventSource reconnects automatically. Keep the last authoritative view
      // visible; its own freshness/connection fields remain the source of truth.
    }
    const onAuthorityError = () => {
      if (!active) return
      // Missing per-symbol live views are handled by load(). Do not unpin a search
      // because the stream has nothing to add; keep the last healthy forecast.
      if (!requestedSymbol && requestedContext) setRequestedContext(null)
    }
    stream?.addEventListener('projection', onProjection as EventListener)
    stream?.addEventListener('authority-error', onAuthorityError)
    stream?.addEventListener('error', onStreamFailure)
    return () => {
      active = false
      stream?.removeEventListener('projection', onProjection as EventListener)
      stream?.removeEventListener('authority-error', onAuthorityError)
      stream?.removeEventListener('error', onStreamFailure)
      stream?.close()
    }
  }, [requestedContext, requestedSymbol, source.url, source.streamUrl])

  const pinSymbol = useCallback((symbol: string) => {
    setForecastStatus(null)
    setRequestedSymbol(symbol)
  }, [])
  const requestForecast = useCallback((symbol: string) => {
    setForecastStatus(null)
    setProposalSymbol(symbol)
    setRequestedSymbol(symbol)
  }, [])

  if (error) return <LoadState title="Market data unavailable" detail={error} />
  if (!view) return <LoadState title="Loading market data" detail="Waiting for an authoritative projection…" />
  const contextProps = {
    requestedContext,
    onContextRequest: setRequestedContext,
    onContextReset: () => setRequestedContext(null),
  }
  const moverProps = {
    moverSelected: view.symbol,
    onMoverSelect: pinSymbol,
    forecastStatus,
    onTickerSelect: requestForecast,
    proposalSymbol,
    onProposalClose: () => setProposalSymbol(null),
  }
  return contractPairs(view.contracts, view.underlyingPrice).length > 0
    ? <ContractApplication key={view.symbol} view={view} {...contextProps} {...moverProps} />
    : <ReplayApplication key={view.symbol} view={view} {...contextProps} {...moverProps} />
}

function projectionSource(selection: OperatingContextSelection | null, symbol: string | null): { url: string | null; streamUrl: string | null; error: string | null } {
  const parameters = new URLSearchParams(window.location.search)
  const explicit = parameters.get('source') ?? parameters.get('replay')
  const value = explicit ?? '/projection-api/view'
  const resolved = new URL(value, window.location.href)
  if (resolved.origin !== window.location.origin) {
    return { url: null, streamUrl: null, error: 'The market-data projection must use the same origin as the application.' }
  }
  const stream = explicit ? null : new URL('/projection-api/stream', window.location.href)
  if (!explicit && symbol) resolved.searchParams.set('symbol', symbol)
  if (stream && symbol) stream.searchParams.set('symbol', symbol)
  if (selection) {
    resolved.searchParams.set('marketHours', selection.marketHours)
    resolved.searchParams.set('executionMode', selection.executionMode)
    resolved.searchParams.set('brokerEnvironment', selection.brokerEnvironment)
    stream?.searchParams.set('marketHours', selection.marketHours)
    stream?.searchParams.set('executionMode', selection.executionMode)
    stream?.searchParams.set('brokerEnvironment', selection.brokerEnvironment)
  }
  return { url: resolved.toString(), streamUrl: stream?.toString() ?? null, error: null }
}

async function loadAuthoritativeProjection(
  url: string,
  symbol: string | null,
): Promise<{ view: PredictiveTradeView; recordedFallback: boolean }> {
  try {
    return { view: await authoritativeAdapter(url).load(), recordedFallback: false }
  } catch (reason: unknown) {
    if (!symbol || !projectionUnavailable(reason)) throw reason
    const fallback = new URL(`/views/${encodeURIComponent(symbol)}.json`, window.location.href)
    if (fallback.origin !== window.location.origin) throw reason
    const view = await authoritativeAdapter(fallback.toString()).load()
    if (view.symbol !== symbol) throw reason
    return { view, recordedFallback: true }
  }
}

function projectionUnavailable(reason: unknown): boolean {
  return reason instanceof Error && /unavailable \(\d{3}\)/.test(reason.message)
}

function samePaintedView(current: PredictiveTradeView | null, next: PredictiveTradeView): boolean {
  return current !== null
    && current.symbol === next.symbol
    && current.snapshotId === next.snapshotId
    && current.decisionTimestamp === next.decisionTimestamp
    && current.underlyingPrice === next.underlyingPrice
    && current.freshnessMs === next.freshnessMs
    && current.modelUpProbability === next.modelUpProbability
    && current.provenance.dataState === next.provenance.dataState
    && current.actual.length === next.actual.length
    && current.actual.at(-1)?.price === next.actual.at(-1)?.price
    && current.tastycast?.forecastId === next.tastycast?.forecastId
    && current.tastycast?.horizons[0]?.probabilityUp === next.tastycast?.horizons[0]?.probabilityUp
}

interface ContextControlProps {
  requestedContext: OperatingContextSelection | null
  onContextRequest: (selection: OperatingContextSelection) => void
  onContextReset: () => void
}

interface MoverSelectionProps {
  moverSelected: string
  onMoverSelect: (symbol: string) => void
  forecastStatus: string | null
  onTickerSelect: (symbol: string) => void
  proposalSymbol: string | null
  onProposalClose: () => void
}

function ContractApplication({ view, moverSelected, onMoverSelect, forecastStatus, onTickerSelect, proposalSymbol, onProposalClose, ...context }: { view: PredictiveTradeView } & ContextControlProps & MoverSelectionProps) {
  const dockView = useDeferredValue(view)
  const [cockpitOpen, setCockpitOpen] = useState(false)
  const pairs = useMemo(
    () => contractPairs(view.contracts, view.underlyingPrice),
    [view.contracts, view.underlyingPrice],
  )
  const [scan, dispatch] = useReducer(
    (state: ReturnType<typeof initialScanState>, event: Parameters<typeof reduceScan>[1]) =>
      reduceScan(state, event, pairs),
    pairs,
    initialScanState,
  )
  const selected = pairs.find((pair) => pair.pairId === scan.selectedPairId) ?? pairs[0]
  const [selectedPosition, selectPosition] = useSelectedPosition(view)
  const [analysisHorizon, setAnalysisHorizon] = useState((view.horizonMinutes ?? 5) * 60)
  const chartView = analysisHorizonView(view, analysisHorizon)
  const forecastAccepted = view.forecastAcceptance?.disposition.startsWith('ACCEPTED_') ?? false
  const opportunities = forecastAccepted ? (view.strategyOpportunities ?? []) : []
  const expressionView = forecastAccepted ? view : { ...view, spreads: [] }
  const [requestedStrategyKey, setRequestedStrategyKey] = useState<string | null>(null)
  const selectedStrategyKey = requestedStrategyKey
    && opportunities.some((item) => item.strategyKey === requestedStrategyKey)
    ? requestedStrategyKey
    : defaultStrategyKey(opportunities, view.structureAdvice?.advisedKind, view.modelUpProbability)
  const selectedOpportunity = opportunities.find((item) => item.strategyKey === selectedStrategyKey)

  useEffect(() => {
    const timer = window.setInterval(() => dispatch({ type: 'TICK' }), 3200)
    return () => window.clearInterval(timer)
  }, [])

  if (!selected) throw new Error('authoritative option projection has no complete call/put pair')

  const selectStrategy = (opportunity: StrategyOpportunityView) => {
    setRequestedStrategyKey(opportunity.strategyKey)
    const contractIds = new Set(opportunity.legs.map((leg) => leg.contractId))
    const target = pairs.find((pair) => contractIds.has(pair.call.contractId) || contractIds.has(pair.put.contractId))
    if (target) dispatch({ type: 'SELECT', pairId: target.pairId })
  }
  const selectMonitoredPosition = (positionId: string) => {
    const position = view.positions.find((candidate) => candidate.positionId === positionId)
    if (position && position.symbol !== view.symbol) {
      onMoverSelect(position.symbol)
      return
    }
    selectPosition(positionId)
  }

  return (
    <ApplicationShell view={view} forecastStatus={forecastStatus} onTickerSelect={onTickerSelect} proposalSymbol={proposalSymbol} onProposalClose={onProposalClose} {...context} actions={(
      <>
        <AnalysisHorizonControl view={view} value={analysisHorizon} onChange={setAnalysisHorizon} />
        <label className="pair-select">
          <span>Strike pair</span>
          <select aria-label="Strike pair" value={selected.pairId} onChange={(event) => dispatch({ type: 'SELECT', pairId: event.target.value })}>
            {pairs.map((pair, index) => (
              <option key={pair.pairId} value={pair.pairId}>
                {pair.call.strike.toFixed(1)}C / {pair.put.strike.toFixed(1)}P{index === 0 ? ' · nearest' : ''}
              </option>
            ))}
          </select>
        </label>
        <button
          type="button"
          className={`mode-button mode-${scan.mode === 'AUTO' ? 'auto active' : 'auto'}`}
          onClick={() => dispatch({ type: scan.mode === 'AUTO' ? 'LOCK' : 'AUTO' })}
        >{scan.mode === 'AUTO' ? 'Stop cycling' : 'Cycle pairs'}</button>
      </>
    )} cockpitOpen={cockpitOpen} onCockpitToggle={() => setCockpitOpen((open) => !open)}>
      <MoverRail movers={view.movers} positions={view.positions} selected={moverSelected} onSelect={onMoverSelect} availability={view.availability.movers} />
      {cockpitOpen ? (
        <Cockpit control={dockView.controlPlane} positions={dockView.positions} onClose={() => setCockpitOpen(false)} />
      ) : (
      <div className="primary-workspace">
        <PredictiveChart
          key={`${view.symbol}:${selectedPosition?.positionId ?? `${selected.call.contractId}:${selected.put.contractId}`}`}
          view={chartView}
          callContract={analysisHorizon === (view.horizonMinutes ?? 5) * 60 ? selected.call : undefined}
          putContract={analysisHorizon === (view.horizonMinutes ?? 5) * 60 ? selected.put : undefined}
          position={selectedPosition}
          onPause={() => dispatch({ type: 'PAUSE' })}
          onResume={() => window.setTimeout(() => dispatch({ type: 'RESUME' }), 650)}
        />
        <ForecastAcceptanceBar acceptance={view.forecastAcceptance} />
        <WorkspaceDock tabs={[
          {
            id: 'OVERVIEW',
            label: 'Overview',
            content: <div className="workspace-overview"><MetricCards view={dockView} pair={selected} /><TastyCastPanel forecast={dockView.tastycast} /></div>,
          },
          {
            id: 'MODELS',
            label: 'Models',
            count: ensembleModelCount(dockView),
            content: <ForecastModels view={dockView} />,
          },
          { id: 'WAVE', label: 'Wave', content: <WaveTraderPanel evaluation={view.waveTrader} /> },
          {
            id: 'STRATEGIES',
            label: 'Expressions',
            count: opportunities.length,
            content: <StrategyRibbon opportunities={opportunities} selectedStrategyKey={selectedStrategyKey} forecastAcceptance={dockView.forecastAcceptance} forecastCompatibility={dockView.forecastCompatibility} structureAdvice={dockView.structureAdvice} onSelect={selectStrategy} />,
          },
          { id: 'SPREADS', label: 'Spreads', count: expressionView.spreads.length, content: <SpreadLab view={forecastAccepted ? dockView : { ...dockView, spreads: [] }} /> },
          {
            id: 'POSITIONS',
            label: 'Positions',
            count: dockView.positions.filter((position) => position.status !== 'CLOSED').length,
            content: <PositionMonitor view={dockView} selectedPositionId={selectedPosition?.positionId} onPositionSelect={selectMonitoredPosition} />,
          },
          {
            id: 'PAIRS',
            label: 'Pairs',
            count: pairs.length,
            content: <StrikeLadder pairs={pairs} selectedPairId={scan.selectedPairId} onSelect={(pairId) => dispatch({ type: 'SELECT', pairId })} references={dockView.optionChain} />,
          },
          { id: 'RESEARCH', label: 'Research', content: <ResearchDashboard view={dockView} /> },
          { id: 'OPERATIONS', label: 'Operations', content: <CockpitDockHint control={dockView.controlPlane} onOpen={() => setCockpitOpen(true)} /> },
        ]} />
      </div>
      )}
      <DecisionRail view={view} pair={selected} opportunity={selectedOpportunity} position={selectedPosition} />
    </ApplicationShell>
  )
}

function ReplayApplication({ view, moverSelected, onMoverSelect, forecastStatus, onTickerSelect, proposalSymbol, onProposalClose, ...context }: { view: PredictiveTradeView } & ContextControlProps & MoverSelectionProps) {
  const dockView = useDeferredValue(view)
  const [cockpitOpen, setCockpitOpen] = useState(false)
  const [selectedPosition, selectPosition] = useSelectedPosition(view)
  const [analysisHorizon, setAnalysisHorizon] = useState((view.horizonMinutes ?? 5) * 60)
  const chartView = analysisHorizonView(view, analysisHorizon)
  const pairs = optionReferencePairs(view.optionChain ?? [], view.underlyingPrice)
  const [scan, dispatch] = useReducer(
    (state: ReturnType<typeof initialScanState>, event: Parameters<typeof reduceScan>[1]) =>
      reduceScan(state, event, pairs),
    pairs,
    initialScanState,
  )
  const selected = pairs.find((pair) => pair.pairId === scan.selectedPairId) ?? pairs[0]
  const forecastAccepted = view.forecastAcceptance?.disposition.startsWith('ACCEPTED_') ?? false
  const opportunities = forecastAccepted ? (view.strategyOpportunities ?? []) : []
  const expressionView = forecastAccepted ? view : { ...view, spreads: [] }
  const [requestedStrategyKey, setRequestedStrategyKey] = useState<string | null>(null)
  const selectedStrategyKey = requestedStrategyKey
    && opportunities.some((item) => item.strategyKey === requestedStrategyKey)
    ? requestedStrategyKey
    : defaultStrategyKey(opportunities, view.structureAdvice?.advisedKind, view.modelUpProbability)
  const selectedOpportunity = opportunities.find((item) => item.strategyKey === selectedStrategyKey)
  const selectMonitoredPosition = (positionId: string) => {
    const position = view.positions.find((candidate) => candidate.positionId === positionId)
    if (position && position.symbol !== view.symbol) {
      onMoverSelect(position.symbol)
      return
    }
    selectPosition(positionId)
  }

  useEffect(() => {
    if (pairs.length < 2) return
    const timer = window.setInterval(() => dispatch({ type: 'TICK' }), 3200)
    return () => window.clearInterval(timer)
  }, [pairs.length])

  return (
    <ApplicationShell view={view} forecastStatus={forecastStatus} onTickerSelect={onTickerSelect} proposalSymbol={proposalSymbol} onProposalClose={onProposalClose} {...context} actions={(
      <>
        <AnalysisHorizonControl view={view} value={analysisHorizon} onChange={setAnalysisHorizon} />
        <label className="pair-select">
          <span>Strike pair</span>
          <select
            aria-label="Strike pair"
            value={selected?.pairId ?? ''}
            disabled={pairs.length === 0 || Boolean(selectedPosition)}
            onChange={(event) => dispatch({ type: 'SELECT', pairId: event.target.value })}
          >
            {pairs.map((pair, index) => (
              <option key={pair.pairId} value={pair.pairId}>
                {pair.call.strike.toFixed(1)}C / {pair.put.strike.toFixed(1)}P{index === 0 ? ' · nearest' : ''}
              </option>
            ))}
          </select>
        </label>
        <button
          type="button"
          className={`mode-button mode-${scan.mode === 'AUTO' ? 'auto active' : 'auto'}`}
          disabled={pairs.length < 2 || Boolean(selectedPosition)}
          onClick={() => dispatch({ type: scan.mode === 'AUTO' ? 'LOCK' : 'AUTO' })}
        >{scan.mode === 'AUTO' ? 'Stop cycling' : 'Cycle pairs'}</button>
      </>
    )} cockpitOpen={cockpitOpen} onCockpitToggle={() => setCockpitOpen((open) => !open)}>
      <MoverRail movers={view.movers} positions={view.positions} selected={moverSelected} onSelect={onMoverSelect} availability={view.availability.movers} />
      {cockpitOpen ? (
        <Cockpit control={dockView.controlPlane} positions={dockView.positions} onClose={() => setCockpitOpen(false)} />
      ) : (
      <div className="primary-workspace">
        <PredictiveChart
          key={`${view.symbol}:${selectedPosition?.positionId ?? `${selected?.call.contractId ?? 'underlying'}:${selected?.put.contractId ?? ''}`}`}
          view={chartView}
          callReference={selected?.call}
          putReference={selected?.put}
          position={selectedPosition}
          onPause={() => dispatch({ type: 'PAUSE' })}
          onResume={() => window.setTimeout(() => dispatch({ type: 'RESUME' }), 650)}
        />
        <ForecastAcceptanceBar acceptance={view.forecastAcceptance} />
        <WorkspaceDock tabs={[
          {
            id: 'OVERVIEW',
            label: 'Overview',
            content: <div className="workspace-overview"><MetricCards view={dockView} /><TastyCastPanel forecast={dockView.tastycast} /></div>,
          },
          {
            id: 'MODELS',
            label: 'Models',
            count: ensembleModelCount(dockView),
            content: <ForecastModels view={dockView} />,
          },
          { id: 'WAVE', label: 'Wave', content: <WaveTraderPanel evaluation={view.waveTrader} /> },
          {
            id: 'STRATEGIES',
            label: 'Expressions',
            count: opportunities.length,
            content: <StrategyRibbon opportunities={opportunities} selectedStrategyKey={selectedStrategyKey} forecastAcceptance={dockView.forecastAcceptance} forecastCompatibility={dockView.forecastCompatibility} structureAdvice={dockView.structureAdvice} onSelect={(opportunity) => setRequestedStrategyKey(opportunity.strategyKey)} />,
          },
          { id: 'SPREADS', label: 'Spreads', count: expressionView.spreads.length, content: <SpreadLab view={forecastAccepted ? dockView : { ...dockView, spreads: [] }} /> },
          {
            id: 'POSITIONS',
            label: 'Positions',
            count: dockView.positions.filter((position) => position.status !== 'CLOSED').length,
            content: <PositionMonitor view={dockView} selectedPositionId={selectedPosition?.positionId} onPositionSelect={selectMonitoredPosition} />,
          },
          {
            id: 'PAIRS',
            label: 'Pairs',
            count: pairs.length,
            content: (
              <StrikeLadder
                pairs={[]}
                selectedPairId=""
                onSelect={() => undefined}
                references={dockView.optionChain}
                referencePairs={pairs}
                selectedReferencePairId={scan.selectedPairId}
                onReferenceSelect={(pairId) => dispatch({ type: 'SELECT', pairId })}
              />
            ),
          },
          { id: 'RESEARCH', label: 'Research', content: <ResearchDashboard view={dockView} /> },
          { id: 'OPERATIONS', label: 'Operations', content: <CockpitDockHint control={dockView.controlPlane} onOpen={() => setCockpitOpen(true)} /> },
        ]} />
      </div>
      )}
      <DecisionRail view={view} opportunity={selectedOpportunity} position={selectedPosition} />
    </ApplicationShell>
  )
}

function useSelectedPosition(view: PredictiveTradeView): [PositionView | undefined, (positionId: string) => void] {
  const [requestedPositionId, setRequestedPositionId] = useState<string | null>(null)
  const positions = view.positions
    .filter((position) => position.symbol === view.symbol && position.status !== 'CLOSED')
    .sort((left, right) => positionPriority(left) - positionPriority(right)
      || left.openedAt.localeCompare(right.openedAt)
      || left.positionId.localeCompare(right.positionId))
  const selected = positions.find((position) => position.positionId === requestedPositionId) ?? positions[0]
  return [selected, setRequestedPositionId]
}

function positionPriority(position: PositionView): number {
  if (position.managerAction === 'EXIT_REQUIRED') return 0
  if (position.managerAction === 'MANAGEMENT_BLOCKED') return 1
  return 2
}

export function defaultStrategyKey(
  opportunities: StrategyOpportunityView[],
  advisedKind?: string,
  probabilityUp?: number | null,
): string | null {
  if (advisedKind && advisedKind !== 'NONE') {
    const advised = opportunities.find((item) => item.kind === advisedKind)
    if (advised) return advised.strategyKey
  }
  const directionAligned = typeof probabilityUp === 'number'
    ? opportunities.filter((item) => strategyIsBullish(item.kind) === (probabilityUp >= 0.5))
    : []
  const pool = directionAligned.length > 0 ? directionAligned : opportunities
  const ranked = [...pool].sort((left, right) => {
    const dispositionRank = (item: StrategyOpportunityView) => item.tradeQualification?.disposition === 'SHADOW_PASS'
      ? 0
      : item.tradeQualification?.disposition === 'INDETERMINATE'
        ? 1
        : 2
    const fitRank = (item: StrategyOpportunityView) => item.forecastFit === 'MATCH'
      ? 0
      : item.forecastFit === 'ALTERNATE'
        ? 1
        : 2
    return dispositionRank(left) - dispositionRank(right)
      || fitRank(left) - fitRank(right)
      || right.rankingScore - left.rankingScore
      || left.strategyKey.localeCompare(right.strategyKey)
  })
  return ranked[0]?.strategyKey
    ?? null
}

function strategyIsBullish(kind: StrategyOpportunityView['kind']): boolean {
  return kind === 'LONG_CALL' || kind === 'BULL_CALL_DEBIT' || kind === 'BULL_PUT_CREDIT'
}

function AnalysisHorizonControl({
  view,
  value,
  onChange,
}: {
  view: PredictiveTradeView
  value: number
  onChange: (value: number) => void
}) {
  const horizons = view.tastycast?.horizons ?? []
  if (horizons.length < 2) return null
  return (
    <label className="pair-select analysis-horizon-select">
      <span>Analysis horizon</span>
      <select aria-label="Analysis horizon" value={value} onChange={(event) => onChange(Number(event.target.value))}>
        {horizons.map((horizon) => <option key={horizon.horizonSeconds} value={horizon.horizonSeconds}>{horizon.horizonSeconds / 60}m</option>)}
      </select>
    </label>
  )
}

function analysisHorizonView(view: PredictiveTradeView, horizonSeconds: number): PredictiveTradeView {
  const horizon = view.tastycast?.horizons.find((candidate) => candidate.horizonSeconds === horizonSeconds)
  if (!horizon || horizonSeconds === (view.horizonMinutes ?? 5) * 60) return view
  return {
    ...view,
    horizonMinutes: horizonSeconds / 60,
    forecast: horizon.path,
    modelUpProbability: horizon.probabilityUp,
    confidence: horizon.directionAgreement,
  }
}

function ApplicationShell({
  view,
  requestedContext,
  onContextRequest,
  onContextReset,
  forecastStatus,
  onTickerSelect,
  proposalSymbol,
  onProposalClose,
  actions,
  cockpitOpen,
  onCockpitToggle,
  children,
}: {
  view: PredictiveTradeView
  requestedContext: OperatingContextSelection | null
  onContextRequest: (selection: OperatingContextSelection) => void
  onContextReset: () => void
  forecastStatus: string | null
  onTickerSelect: (symbol: string) => void
  proposalSymbol: string | null
  onProposalClose: () => void
  actions: ReactNode
  cockpitOpen: boolean
  onCockpitToggle: () => void
  children: ReactNode
}) {
  const state = view.provenance.dataState
  const live = state === 'LIVE_HEALTHY'
  const hybrid = state === 'HYBRID_READ_ONLY'
  const stale = state === 'STALE'
  const unavailable = state === 'UNAVAILABLE'
  const authorityLabel = live
    ? 'LIVE · AUTHORITATIVE MARKET DATA'
    : hybrid
      ? 'HYBRID · LIVE TASTYTRADE MARKET (READ ONLY)'
      : stale
      ? 'STALE · LAST AUTHORITATIVE SNAPSHOT'
      : unavailable
        ? 'UNAVAILABLE · AUTHORITATIVE DATA MISSING'
        : 'REPLAY · RECORDED MARKET DATA'
  const priceLabel = unavailable
    ? 'last accepted underlying price'
    : stale
      ? 'last authoritative underlying price'
      : live || hybrid
        ? 'authoritative underlying price'
        : 'recorded underlying price'
  const simulation = simulationStatus(view)
  const universe = useMemo(
    () => searchUniverse(
      [view.symbol, ...view.movers.map((mover) => mover.symbol), ...view.positions.map((position) => position.symbol)],
      view.discoveryUniverse ?? [],
    ),
    [view.symbol, view.movers, view.positions, view.discoveryUniverse],
  )
  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand-mark"><span>T6</span></div>
        <div className="brand-copy"><strong>Tasty 6</strong><span>Predictive trading laboratory</span></div>
        <div className="status-cluster">
          <div className={`authority-banner authority-${state.toLowerCase()}`} role="status"><i /> {authorityLabel}</div>
          <div className={`simulation-banner simulation-${simulation.tone}`} role="status" title={simulation.detail}>
            <i /> <span><strong>{simulation.label}</strong><small>{simulation.detail}</small></span>
          </div>
          <button
            type="button"
            className={`cockpit-toggle${cockpitOpen ? ' active' : ''}`}
            aria-pressed={cockpitOpen}
            onClick={onCockpitToggle}
          >{cockpitOpen ? 'Close cockpit' : 'Cockpit'}</button>
        </div>
        <OperatingContextControl
          active={view.operatingContext}
          requested={requestedContext}
          onRequest={onContextRequest}
          onReset={onContextReset}
        />
        <ThemeToggle />
        <LiveArmControl
          key={`${state}:${view.liveControl.gatewayState}:${view.liveControl.gateDecisionId ?? 'none'}:${view.liveControl.orderFingerprint ?? 'none'}`}
          view={view}
        />
      </header>

      <main>
        <section className="market-hero">
          <div>
            <p className="eyebrow">Selected market · search and forecast</p>
            <div className="symbol-line"><h1>{view.symbol}</h1><span>{view.marketState ?? 'Replay'}</span></div>
            <p className="lineage">{view.snapshotId} · {view.predictionId ?? 'prediction unavailable'}</p>
            <TickerSearch
              key={view.symbol}
              current={view.symbol}
              universe={universe}
              status={forecastStatus}
              onSelect={onTickerSelect}
            />
          </div>
          <MarketDecisionSummary view={view} />
          <div className="hero-price"><AnimatedNumber value={view.underlyingPrice} format={price} /><small>{priceLabel}</small></div>
          <div className="hero-actions" aria-label="Strike scan controls">{actions}</div>
        </section>

        <SessionStrip view={view} />
        <div className="workspace-grid">{children}</div>
      </main>

      <footer>
        <span>Authority: {view.provenance.dataState}</span>
        <span>{view.provenance.label}</span>
        <span>Broker write capability: {view.liveControl.brokerWriteCapability}</span>
      </footer>
      {proposalSymbol && (
        <ForecastProposalDialog
          key={proposalSymbol}
          symbol={proposalSymbol}
          view={view}
          status={forecastStatus}
          onClose={onProposalClose}
        />
      )}
    </div>
  )
}

function MarketDecisionSummary({ view }: { view: PredictiveTradeView }) {
  const horizon = view.tastycast?.horizons.find((item) => item.horizonSeconds === (view.horizonMinutes ?? 5) * 60)
    ?? view.tastycast?.horizons[0]
  const terminal = horizon?.path.at(-1) ?? view.forecast.at(-1)
  const percent = (value: number | null | undefined) => value == null ? '—' : `${(value * 100).toFixed(1)}%`
  return (
    <div className="market-decision-summary" aria-label="Selected market forecast summary">
      <div><span>P↑</span><strong>{percent(horizon?.probabilityUp ?? view.modelUpProbability)}</strong></div>
      <div><span>P50</span><strong>{terminal ? price(terminal.p50) : '—'}</strong></div>
      <div><span>80% range</span><strong>{terminal ? `${price(terminal.p10)}–${price(terminal.p90)}` : '—'}</strong></div>
      <div><span>Regime</span><strong>{view.tastycast?.regime.replaceAll('_', ' ') ?? 'BASELINE'}</strong></div>
    </div>
  )
}

function simulationStatus(view: PredictiveTradeView): { label: string; detail: string; tone: 'ready' | 'replay' | 'offline' } {
  const state = view.availability.simulation
  if (state === 'ACTIVE_SIMULATION_EXECUTION' || state === 'CONTINUOUS_SIM_SELECTOR_EXCHANGE_MANAGER') {
    return { label: 'SIM ENGINE ACTIVE', detail: 'simulated order, fill, and position manager connected', tone: 'ready' }
  }
  if (state === 'REPLAY_SIMULATION_EVIDENCE' || (view.provenance.dataState === 'REPLAY' && view.positions.some((item) => item.source === 'SIM'))) {
    return { label: 'SIM EVIDENCE REPLAY', detail: 'recorded simulated fills and management decisions', tone: 'replay' }
  }
  return {
    label: 'SIM ENGINE OFFLINE',
    detail: state === 'OBSERVATION_ONLY_NO_ORDER_LOOP'
      ? 'market, movers, and forecasts only; no simulated order loop'
      : 'no authoritative simulated order and position loop is connected',
    tone: 'offline',
  }
}

function LoadState({ title, detail }: { title: string; detail: string }) {
  return (
    <main className="load-state" role="status">
      <div className="panel"><h1>{title}</h1><p>{detail}</p><p>Broker write capability: NONE</p></div>
    </main>
  )
}
