import type {
  ContractView,
  ForecastPoint,
  ForecastCompatibilityEvidenceView,
  ForecastCompatibilitySummaryView,
  MoverView,
  OptionReferenceView,
  PnlForecastPoint,
  PositionView,
  PositionMarkView,
  PredictiveTradeView,
  PricePoint,
  ResearchDailySummaryView,
  ResearchMetricView,
  ResearchReportView,
  ResearchTradeView,
  StrikeModelComparisonView,
  StrikeModelEvidenceView,
  V4ForecastCenterView,
  ForecastStructureAdviceView,
  SpreadLegView,
  SpreadView,
  StrategyOpportunityView,
} from '../domain/view'
import type { PredictiveViewAdapter } from './types'

const dataStates = new Set(['REPLAY', 'HYBRID_READ_ONLY', 'LIVE_HEALTHY', 'STALE', 'UNAVAILABLE'])
const optionSides = new Set(['CALL', 'PUT'])
const brokerWriteCapabilities = new Set(['NONE', 'CONFIRMED_ONLY'])
const gatewayStates = new Set(['UNAVAILABLE', 'READY', 'BLOCKED'])
const spreadKinds = new Set([
  'BULL_CALL_DEBIT',
  'BULL_PUT_CREDIT',
  'BEAR_PUT_DEBIT',
  'BEAR_CALL_CREDIT',
  'CALL_CALENDAR_DEBIT',
  'PUT_CALENDAR_DEBIT',
  'IRON_CONDOR',
  'IRON_BUTTERFLY',
  'CALL_BUTTERFLY',
  'PUT_BUTTERFLY',
])
const strategyKinds = new Set(['LONG_CALL', 'LONG_PUT', ...spreadKinds])
const researchTradeStatuses = new Set(['OPEN', 'EXIT_PENDING', 'CLOSED'])
const researchTradeResults = new Set(['OPEN', 'WIN', 'LOSS', 'BREAKEVEN'])
const structureLegCounts = new Map<string, number>([
  ['BULLCALLDEBIT', 2],
  ['BULLPUTCREDIT', 2],
  ['BEARPUTDEBIT', 2],
  ['BEARCALLCREDIT', 2],
  ['CALLCALENDARDEBIT', 2],
  ['PUTCALENDARDEBIT', 2],
  ['IRONCONDOR', 4],
  ['IRONBUTTERFLY', 4],
  ['CALLBUTTERFLY', 3],
  ['PUTBUTTERFLY', 3],
])

function structureLegCount(structure: string): number {
  return structureLegCounts.get(structure.replaceAll('_', '').toUpperCase()) ?? 2
}
const strategyRankingLabels = new Set(['BEST_DIRECTIONAL_EDGE', 'HIGHEST_EXPECTED_VALUE', 'BEST_RISK_EFFICIENCY', 'BEST_BALANCED'])
const priceEffects = new Set(['DEBIT', 'CREDIT'])
const spreadRankingLabels = new Set([
  'PARETO_FRONTIER',
  'BEST_DIRECTIONAL_EDGE',
  'HIGHEST_EXPECTED_VALUE',
  'BEST_RISK_EFFICIENCY',
  'BEST_DOWNSIDE_ADJUSTED',
  'BEST_BALANCED',
])
const marketHours = new Set(['NORMAL', 'EXTENDED'])
const executionModes = new Set(['SIM', 'LIVE'])
const brokerEnvironments = new Set(['PROD', 'CERT'])
const connectionStates = new Set(['CONNECTED', 'RECONNECTING', 'DISCONNECTED', 'REPLAY'])
const positionSources = new Set(['SIM', 'LIVE'])
const managerActions = new Set(['PENDING_MARK', 'HOLD', 'EXIT_REQUIRED', 'CLOSE_SHORT_KEEP_LONG', 'CLOSE_RESIDUAL_LONG', 'MANAGEMENT_BLOCKED', 'CLOSED'])
const evidenceAuthorityLevels = new Set(['REFERENCE_ONLY', 'QUOTE_FRESH', 'GREEKS_FRESH', 'MODEL_ELIGIBLE', 'SCENARIO_EVALUATED', 'CALIBRATED', 'VALIDATED', 'GATE_ELIGIBLE'])
const modeledOptionAvailability = new Set(['AVAILABLE', 'SCENARIO_EVALUATED', 'SCENARIO_EVALUATED_UNCALIBRATED'])

export function authoritativeAdapter(url: string): PredictiveViewAdapter {
  return {
    load: async () => {
      const response = await fetch(url, { credentials: 'same-origin', cache: 'no-store' })
      if (!response.ok) throw new Error(`Authoritative projection unavailable (${response.status})`)
      const candidate: unknown = await response.json()
      return parseAuthoritativeView(candidate)
    },
  }
}

export function parseAuthoritativeView(candidate: unknown): PredictiveTradeView {
  normalizeOptionalShadowChallengers(candidate)
  dropMismatchedForecastCompatibility(candidate)
  const reason = contractBreakReason(candidate)
  if (reason) {
    throw new Error(`Authoritative projection failed its runtime contract (${reason})`)
  }
  return candidate as PredictiveTradeView
}

function dropMismatchedForecastCompatibility(value: unknown): void {
  if (!record(value) || !nonEmpty(value.predictionId)) return
  if (record(value.forecastCompatibility)) {
    const evidence = value.forecastCompatibility.evidence
    const mismatched = Array.isArray(evidence) && evidence.some((item) => record(item)
      && nonEmpty(item.forecastId)
      && item.forecastId !== value.predictionId)
    if (mismatched) {
      delete value.forecastCompatibility
      if (Array.isArray(value.strategyOpportunities)) {
        for (const item of value.strategyOpportunities) {
          if (record(item)) delete item.forecastCompatibility
        }
      }
    }
  }
  if (!record(value.forecastAcceptance) || !nonEmpty(value.forecastAcceptance.acceptanceId)) return
  const acceptanceId = value.forecastAcceptance.acceptanceId
  if (Array.isArray(value.spreads)) {
    value.spreads = value.spreads.filter((item) => !record(item)
      || !nonEmpty(item.forecastAcceptanceId)
      || item.forecastAcceptanceId === acceptanceId)
  }
  if (Array.isArray(value.strategyOpportunities)) {
    value.strategyOpportunities = value.strategyOpportunities.filter((item) => !record(item)
      || !nonEmpty(item.forecastAcceptanceId)
      || item.forecastAcceptanceId === acceptanceId)
  }
}

function normalizeOptionalShadowChallengers(value: unknown): void {
  if (!record(value) || !record(value.tastycast)) return
  const tastycast = value.tastycast
  if (record(tastycast.barrierSurface) && Array.isArray(tastycast.barrierSurface.barriers)) {
    for (const barrier of tastycast.barrierSurface.barriers) {
      if (record(barrier) && record(barrier.challenger)) {
        normalizeBarrierProbabilityList(barrier.challenger.probabilities)
      }
    }
  }
  if (Array.isArray(tastycast.strikeMap)) {
    for (const strike of tastycast.strikeMap) {
      if (record(strike) && record(strike.challenger)) {
        normalizeBarrierProbabilityList(strike.challenger.probabilities)
      }
    }
  }
}

function normalizeBarrierProbabilityList(value: unknown): void {
  if (!Array.isArray(value)) return
  let priorTouch = 0
  for (const item of value) {
    if (!record(item) || !finite(item.probabilityTouch) || !finite(item.probabilityTerminalCross)) continue
    const touch = Math.min(1, Math.max(priorTouch, item.probabilityTouch, 0))
    item.probabilityTouch = touch
    item.probabilityTerminalCross = Math.min(touch, Math.max(0, item.probabilityTerminalCross))
    priorTouch = touch
  }
}

function contractBreakReason(value: unknown): string | null {
  if (!record(value) || !record(value.provenance) || !record(value.availability) || !record(value.liveControl) || !record(value.operatingContext)) {
    return 'envelope'
  }
  if (!isAuthoritativeView(value)) {
    const view = value as Record<string, unknown>
    if (view.controlPlane !== undefined) {
      const reason = controlPlaneBreakReason(view.controlPlane)
      if (reason) return `controlPlane.${reason}`
    }
    if (view.waveChart !== undefined && !waveChart(view.waveChart, String((view as { symbol?: string }).symbol ?? ''))) return 'waveChart'
    if (view.tastycast !== undefined) {
      const tastycastReason = tastycastBreakReason(view.tastycast, String((view as { symbol?: string }).symbol ?? ''))
      if (tastycastReason) return `tastycast.${tastycastReason}`
    }
    if (view.forecastAcceptance !== undefined && !forecastAcceptance(view.forecastAcceptance, (view as { predictionId?: string | null }).predictionId ?? null)) return 'forecastAcceptance'
    if (view.forecastCompatibility !== undefined && !forecastCompatibilitySummary(view.forecastCompatibility, (view as { predictionId?: string | null }).predictionId ?? null)) return 'forecastCompatibility'
    if (view.research !== undefined && !researchReport(view.research)) return 'research'
    if (view.v4ForecastCenter !== undefined && !v4ForecastCenter(view.v4ForecastCenter, String((view as { symbol?: string }).symbol ?? ''))) return 'v4ForecastCenter'
    if (view.structureAdvice !== undefined && !structureAdvice(view.structureAdvice, (view as { predictionId?: string | null }).predictionId ?? null)) return 'structureAdvice'
    if (view.runState !== undefined && !runState(view.runState)) return 'runState'
    if (view.discoveryUniverse !== undefined && !discoveryUniverse(view.discoveryUniverse)) return 'discoveryUniverse'
    if (!Array.isArray(view.contracts) || !view.contracts.every(contract)) return 'contracts'
    if (!Array.isArray(view.spreads) || !view.spreads.every(spread)) return 'spreads'
    if (view.strategyOpportunities !== undefined
      && (!Array.isArray(view.strategyOpportunities) || !view.strategyOpportunities.every(strategyOpportunity))) return 'strategyOpportunities'
    if (!Array.isArray(view.positions) || !view.positions.every(position)) return 'positions'
    if (!Array.isArray(view.movers) || !view.movers.every(mover)) return 'movers'
    if (view.waveTrader !== undefined && !waveTrader(view.waveTrader, String((view as { symbol?: string }).symbol ?? ''))) return 'waveTrader'
    return 'top-level-or-cross-field'
  }
  return null
}

function isAuthoritativeView(value: unknown): value is PredictiveTradeView {
  if (!record(value) || !record(value.provenance) || !record(value.availability) || !record(value.liveControl) || !record(value.operatingContext)) return false
  const view = value as unknown as PredictiveTradeView
  const optionChain = view.optionChain ?? []
  const predictionPresent = nonEmptyOrNull(view.predictionId)
  const horizonPresent = finiteOrNull(view.horizonMinutes) && (view.horizonMinutes === null || view.horizonMinutes > 0)

  if (!dataStates.has(view.provenance.dataState)
    || !nonEmpty(view.provenance.label)
    || !validTimestamp(view.provenance.generatedAt)
    || !brokerWriteCapabilities.has(view.liveControl.brokerWriteCapability)
    || !gatewayStates.has(view.liveControl.gatewayState)
    || view.liveControl.armRequired !== true
    || !Number.isInteger(view.liveControl.armTtlSeconds)
    || view.liveControl.armTtlSeconds < 1
    || view.liveControl.armTtlSeconds > 300
    || !nonEmptyOrNull(view.liveControl.armEndpoint)
    || !nonEmptyOrNull(view.liveControl.gateDecisionId)
    || !fingerprintOrNull(view.liveControl.orderFingerprint)
    || !marketHours.has(view.operatingContext.marketHours)
    || !executionModes.has(view.operatingContext.executionMode)
    || !brokerEnvironments.has(view.operatingContext.brokerEnvironment)
    || !connectionStates.has(view.operatingContext.connectionState)
    || !validLatency(view.operatingContext.latencyMs, view.operatingContext.latencySource, view.operatingContext.measuredAt)
    || !nonEmpty(view.availability.marketData)
    || !nonEmpty(view.availability.movers)
    || !nonEmpty(view.availability.prediction)
    || !nonEmpty(view.availability.options)
    || !nonEmpty(view.availability.spreads)
    || !nonEmpty(view.availability.positions)
    || (view.availability.simulation !== undefined && !nonEmpty(view.availability.simulation))
    || !nonEmpty(view.symbol)
    || !nonEmpty(view.snapshotId)
    || !predictionPresent
    || !validTimestamp(view.decisionTimestamp)
    || !horizonPresent
    || !finite(view.underlyingPrice)
    || !probabilityOrNull(view.modelUpProbability)
    || !probabilityOrNull(view.confidence)
    || !nonEmptyOrNull(view.calibrationVersion)
    || !nonEmptyOrNull(view.modelVersion)
    || !finite(view.freshnessMs)
    || view.freshnessMs < 0
    || !nonEmptyOrNull(view.marketState)
    || !Array.isArray(view.actual)
    || !view.actual.every(pricePoint)
    || !Array.isArray(view.forecast)
    || !view.forecast.every(forecastPoint)
    || !Array.isArray(view.movers)
    || !view.movers.every(mover)
    || !Array.isArray(optionChain)
    || !optionChain.every(optionReference)
    || !Array.isArray(view.contracts)
    || !view.contracts.every(contract)
    || !Array.isArray(view.spreads)
    || !view.spreads.every(spread)
    || (view.strategyOpportunities !== undefined
      && (!Array.isArray(view.strategyOpportunities)
        || !view.strategyOpportunities.every(strategyOpportunity)))
    || !Array.isArray(view.positions)
    || !view.positions.every(position)
    || (view.tastycast !== undefined && !tastycast(view.tastycast, view.symbol))
    || (view.waveTrader !== undefined && !waveTrader(view.waveTrader, view.symbol))
    || (view.waveChart !== undefined && !waveChart(view.waveChart, view.symbol))
    || (view.forecastAcceptance !== undefined && !forecastAcceptance(view.forecastAcceptance, view.predictionId))
    || (view.forecastCompatibility !== undefined && !forecastCompatibilitySummary(view.forecastCompatibility, view.predictionId))
    || (view.research !== undefined && !researchReport(view.research))
    || (view.v4ForecastCenter !== undefined && !v4ForecastCenter(view.v4ForecastCenter, view.symbol))
    || (view.structureAdvice !== undefined && !structureAdvice(view.structureAdvice, view.predictionId))
    || (view.runState !== undefined && !runState(view.runState))
    || (view.discoveryUniverse !== undefined && !discoveryUniverse(view.discoveryUniverse))
    || (view.controlPlane !== undefined && !controlPlane(view.controlPlane))) return false

  if (view.availability.marketData === 'AVAILABLE' && view.actual.length === 0) return false
  if (view.forecast.length > 0 && (view.predictionId === null || view.horizonMinutes === null || view.modelVersion === null)) return false
  if (view.contracts.length > 0
    && (view.forecast.length === 0 || !modeledOptionAvailability.has(view.availability.options))) return false
  if (view.contracts.length > 0 && !validComparisonPairs(view.contracts)) return false
  if (view.contracts.length > 0 && !view.contracts.every((item) => validPnlHorizon(item, view.horizonMinutes))) return false
  if (view.spreads.length > 0
    && (view.forecast.length === 0
      || (view.availability.spreads !== 'AVAILABLE'
        && view.availability.spreads !== 'SCENARIO_EVALUATED'
        && view.availability.spreads !== 'SCENARIO_EVALUATED_UNCALIBRATED')
      || view.predictionId === null)) return false
  if (((view.strategyOpportunities?.length ?? 0) > 0 || view.spreads.length > 0)
    && view.forecastAcceptance !== undefined
    && !String(view.forecastAcceptance.disposition).startsWith('ACCEPTED_')) return false
  if (view.forecastAcceptance?.policyVersion === 'TASTYCAST_FORECAST_ACCEPTANCE_V1') {
    const acceptanceId = view.forecastAcceptance.acceptanceId
    if (!view.spreads.every((item) => item.forecastAcceptanceId === acceptanceId)
      || !(view.strategyOpportunities ?? []).every((item) => item.forecastAcceptanceId === acceptanceId)) return false
  }
  if (view.liveControl.brokerWriteCapability === 'NONE'
    && (view.liveControl.gatewayState === 'READY'
      || view.liveControl.armEndpoint !== null
      || view.liveControl.gateDecisionId !== null
      || view.liveControl.orderFingerprint !== null)) return false
  if (view.liveControl.gatewayState === 'READY'
    && (view.provenance.dataState !== 'LIVE_HEALTHY'
      || view.liveControl.brokerWriteCapability !== 'CONFIRMED_ONLY'
      || view.liveControl.armEndpoint === null
      || view.liveControl.gateDecisionId === null
      || view.liveControl.orderFingerprint === null)) return false
  if (view.provenance.dataState === 'REPLAY'
    && (view.operatingContext.connectionState !== 'REPLAY'
      || view.operatingContext.executionMode !== 'SIM')) return false
  if (view.provenance.dataState === 'HYBRID_READ_ONLY'
    && (view.operatingContext.connectionState !== 'CONNECTED'
      || view.operatingContext.executionMode !== 'SIM'
      || view.liveControl.brokerWriteCapability !== 'NONE')) return false
  if (view.provenance.dataState === 'LIVE_HEALTHY'
    && view.operatingContext.connectionState !== 'CONNECTED') return false
  if (view.provenance.dataState === 'UNAVAILABLE'
    && view.operatingContext.connectionState !== 'DISCONNECTED') return false
  if (view.operatingContext.executionMode === 'LIVE'
    && view.liveControl.brokerWriteCapability !== 'CONFIRMED_ONLY') return false
  if (view.provenance.dataState === 'REPLAY'
    && view.positions.some((item) => item.source === 'LIVE')) return false
  return unique(view.contracts.map((item) => item.candidateId))
    && unique(view.contracts.map((item) => item.contractId))
    && unique(view.spreads.map((item) => item.candidateId))
    && unique(view.spreads.map((item) => item.evaluationId))
    && unique((view.strategyOpportunities ?? []).map((item) => item.opportunityId))
    && unique((view.strategyOpportunities ?? []).map((item) => item.strategyKey))
    && unique(view.positions.map((item) => item.positionId))
}

function waveTrader(value: unknown, expectedSymbol: string): boolean {
  if (!record(value) || !record(value.action) || !record(value.wave) || !record(value.attack)) return false
  const authority = 'SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY'
  const states = new Set(['DORMANT', 'IGNITION_UP', 'IGNITION_DOWN', 'EXPANSION_UP', 'EXPANSION_DOWN', 'CONTINUATION_UP', 'CONTINUATION_DOWN', 'EXHAUSTION_UP', 'EXHAUSTION_DOWN', 'REVERSAL_UP', 'REVERSAL_DOWN', 'CHOP', 'TERMINATED'])
  const directions = new Set(['DOWN', 'NONE', 'UP'])
  const conditions = new Set(['IGNITION', 'BREAKOUT_EXPANSION', 'MOMENTUM_CONTINUATION', 'SQUEEZE_EXPANSION', 'EXHAUSTION_REVERSAL', 'CHOP_NO_EDGE'])
  const reasons = (candidate: unknown) => Array.isArray(candidate) && candidate.every(nonEmpty)
  const probabilities = (candidate: unknown) => Array.isArray(candidate)
    && candidate.length <= 6
    && candidate.every((item) => record(item)
      && Number.isInteger(item.horizon_seconds)
      && Number(item.horizon_seconds) > 0
      && probability(item.probability))
  if (value.authority !== authority
    || (value.activation !== undefined
      && (!record(value.activation)
        || !nonEmpty(value.activation.activation_id)
        || value.activation.execution_scope !== 'SIM_OPERATING_SELECTION_GATE'
        || value.activation.authority !== 'QUALIFIED_SIM_ACTIVATION_NO_BROKER_WRITE_AUTHORITY'))
    || value.action.authority !== authority
    || value.wave.authority !== authority
    || value.attack.authority !== authority
    || value.action.symbol !== expectedSymbol
    || value.wave.symbol !== expectedSymbol
    || !validTimestamp(value.action.observed_at)
    || !validTimestamp(value.wave.observed_at)
    || !finite(value.action.score) || Number(value.action.score) < 0 || Number(value.action.score) > 100
    || !['QUIET', 'BUILDING', 'SURGING'].includes(String(value.action.state))
    || !directions.has(String(value.action.direction_bias))
    || !finite(value.action.liquidity_score) || Number(value.action.liquidity_score) < 0 || Number(value.action.liquidity_score) > 100
    || !reasons(value.action.reason_codes)
    || !(value.wave.wave_id === null || nonEmpty(value.wave.wave_id))
    || !states.has(String(value.wave.state))
    || !directions.has(String(value.wave.direction))
    || !conditions.has(String(value.wave.condition))
    || !reasons(value.wave.reason_codes)
    || !['OBSERVE_ONLY', 'REJECTED', 'SIM_ELIGIBLE'].includes(String(value.attack.disposition))
    || !reasons(value.attack.reason_codes)) return false
  if (value.forecast === null) return true
  if (!record(value.forecast)) return false
  return value.forecast.authority === authority
    && nonEmpty(value.forecast.wave_id)
    && value.forecast.wave_id === value.wave.wave_id
    && validTimestamp(value.forecast.forecast_at)
    && nonnegativeInteger(value.forecast.wave_age_seconds)
    && probabilities(value.forecast.continuation)
    && probabilities(value.forecast.exhaustion)
    && probabilities(value.forecast.reversal)
    && finite(value.forecast.expected_remaining_mfe_bps)
    && finite(value.forecast.expected_remaining_mae_bps)
    && nonnegativeInteger(value.forecast.predicted_peak_seconds)
    && nonnegativeInteger(value.forecast.expected_remaining_seconds)
    && Number(value.forecast.expected_remaining_seconds) <= 600
    && ['LOW', 'MEDIUM', 'HIGH'].includes(String(value.forecast.quality))
    && probability(value.forecast.confidence)
}

function waveChart(value: unknown, expectedSymbol: string): boolean {
  if (!record(value)) return false
  const allowedHorizons = new Set([60, 300, 900, 1800])
  const states = new Set(['DORMANT', 'IGNITION_UP', 'IGNITION_DOWN', 'EXPANSION_UP', 'EXPANSION_DOWN', 'CONTINUATION_UP', 'CONTINUATION_DOWN', 'EXHAUSTION_UP', 'EXHAUSTION_DOWN', 'REVERSAL_UP', 'REVERSAL_DOWN', 'CHOP', 'TERMINATED'])
  const directions = new Set(['DOWN', 'NONE', 'UP'])
  const conditions = new Set(['IGNITION', 'BREAKOUT_EXPANSION', 'MOMENTUM_CONTINUATION', 'SQUEEZE_EXPANSION', 'EXHAUSTION_REVERSAL', 'CHOP_NO_EDGE'])
  if (value.schemaVersion !== 2
    || value.contractVersion !== 'WAVE_CHART_V2'
    || value.authority !== 'DISPLAY_ONLY_AUTHORITATIVE_EVIDENCE_NO_EXECUTION_AUTHORITY'
    || value.symbol !== expectedSymbol
    || !finite(value.currentPrice) || Number(value.currentPrice) <= 0
    || !validTimestamp(value.observedAt)
    || value.defaultHorizonSeconds !== 300
    || value.maximumWaveHoldSeconds !== 600
    || !Array.isArray(value.actualHistory)
    || value.actualHistory.length === 0
    || !value.actualHistory.every((point) => pricePoint(point) && point.minute <= 0)
    || !Array.isArray(value.volumeHistory)
    || !value.volumeHistory.every((point) => record(point)
      && finite(point.minute) && Number(point.minute) <= 0
      && finite(point.volume) && Number(point.volume) > 0
      && finite(point.relativeVolume) && Number(point.relativeVolume) >= 0
      && finite(point.volumeVelocityZ))
    || !Array.isArray(value.horizons)
    || value.horizons.length !== 4
    || !unique(value.horizons.map((horizon) => record(horizon) ? String(horizon.horizonSeconds) : ''))
    || !value.horizons.every((horizon) => record(horizon)
      && allowedHorizons.has(Number(horizon.horizonSeconds))
      && ((horizon.horizonSeconds === 60 && horizon.role === 'IGNITION')
        || (horizon.horizonSeconds === 300 && horizon.role === 'PRIMARY')
        || ([900, 1800].includes(Number(horizon.horizonSeconds)) && horizon.role === 'CONTEXT'))
      && probability(horizon.probabilityUp)
      && probability(horizon.directionAgreement)
      && Array.isArray(horizon.forecastPath)
      && horizon.forecastPath.length > 0
      && horizon.forecastPath.every(forecastPoint)
      && finiteOrNull(horizon.targetLevel)
      && finiteOrNull(horizon.adverseLevel)
      && probabilityOrNull(horizon.probabilityTargetFirst)
      && probabilityOrNull(horizon.probabilityAdverseFirst)
      && probabilityOrNull(horizon.probabilityNeither)
      && probabilityOrNull(horizon.continuationProbability))
    || !Array.isArray(value.oiZones)
    || !value.oiZones.every((zone) => record(zone)
      && (zone.side === 'CALL' || zone.side === 'PUT')
      && finite(zone.lowerPrice) && finite(zone.upperPrice)
      && Number(zone.lowerPrice) > 0 && Number(zone.upperPrice) >= Number(zone.lowerPrice)
      && nonnegativeInteger(zone.openInterest)
      && nonEmpty(zone.expiration)
      && nonEmpty(zone.label))
    || !(value.selectedAttack === null || strategyOpportunity(value.selectedAttack))) return false
  if (value.wave === null) return true
  if (!record(value.wave)) return false
  const wave = value.wave
  return (wave.waveId === null || nonEmpty(wave.waveId))
    && states.has(String(wave.state))
    && directions.has(String(wave.direction))
    && conditions.has(String(wave.condition))
    && (wave.waveAgeSeconds === null || nonnegativeInteger(wave.waveAgeSeconds))
    && probabilityOrNull(wave.confidence)
    && finiteOrNull(wave.expectedRemainingMfeBps)
    && finiteOrNull(wave.expectedRemainingMaeBps)
    && (wave.predictedPeakSeconds === null || nonnegativeInteger(wave.predictedPeakSeconds))
    && (wave.expectedRemainingSeconds === null
      || (nonnegativeInteger(wave.expectedRemainingSeconds) && Number(wave.expectedRemainingSeconds) <= 600))
    && (wave.expectedPeakAt === null || validTimestamp(wave.expectedPeakAt))
    && finiteOrNull(wave.expectedPeakMinute)
    && finiteOrNull(wave.expectedPeakPrice)
    && (wave.quality === null || ['LOW', 'MEDIUM', 'HIGH'].includes(String(wave.quality)))
    && Array.isArray(wave.reasonCodes)
    && wave.reasonCodes.every(nonEmpty)
}

function controlPlane(value: unknown): boolean {
  return controlPlaneBreakReason(value) === null
}

function controlPlaneBreakReason(value: unknown): string | null {
  if (!record(value) || !record(value.engine) || !record(value.policy)
    || !record(value.funnel) || !record(value.operator)) return 'record'
  const engine = value.engine
  const policy = value.policy
  const funnel = value.funnel
  const operator = value.operator
  const engineStates = new Set(['ACTIVE', 'PAUSED', 'RECOVERING', 'STOPPED'])
  const performanceModes = new Set(['NORMAL', 'DEGRADED', 'OVERLOAD'])
  const policyKeys = [
    'bundleVersion', 'bundleHash', 'forecastAcceptanceVersion', 'optionAuthorityVersion',
    'compatibilityVersion', 'qualificationVersion', 'simExecutionVersion', 'fillVersion',
    'positionVersion',
  ]
  const funnelNumbers = ['forecastAccepted', 'forecastRejected', 'optionEvaluations', 'selected', 'filled', 'open', 'closed']
  if (!simExecutionShape(policy.simExecution)) return 'simExecution'
  if (policy.compiledSimExecution !== undefined && !simExecutionShape(policy.compiledSimExecution)) return 'compiledSimExecution'
  if (!forecastTrade(policy.forecastTrade)) return 'forecastTrade'
  if (!forecastTrade(policy.compiledForecastTrade)) return 'compiledForecastTrade'
  if (!overlay(policy.overlay)) return 'overlay'
  if (!teacher(value.teacher)) return 'teacher'
  if (!compatibilityPopulation(value.compatibilityCounterfactualPopulation)) return 'compatibilityPopulation'
  if (!admissionExplorationPopulation(value.admissionExplorationPopulation)) return 'admissionExploration'
  if (!fastEntry(value.fastEntry)) return 'fastEntry'
  if (value.sensor !== undefined && !sensorHeader(value.sensor)) return 'sensor'
  if (value.flightControl !== undefined && !flightControl(value.flightControl)) return 'flightControl'
  const ok = value.schemaVersion === 1
    && nonEmpty(value.runId)
    && validTimestamp(value.generatedAt)
    && engineStates.has(String(engine.state))
    && finite(engine.sourceLagMs) && Number(engine.sourceLagMs) >= 0
    && typeof engine.recovery === 'boolean'
    && performanceModes.has(String(engine.performanceMode))
    && typeof engine.newEntriesPaused === 'boolean'
    && brokerWriteCapabilities.has(String(engine.brokerWriteCapability))
    && policyKeys.every((key) => nonEmpty(policy[key]))
    && (policy.forecastTradeVersion === undefined || nonEmpty(policy.forecastTradeVersion))
    && funnelNumbers.every((key) => Number.isInteger(funnel[key]) && Number(funnel[key]) >= 0)
    && record(funnel.rejectionReasons)
    && Object.values(funnel.rejectionReasons).every((item) => Number.isInteger(item) && Number(item) >= 0)
    && Array.isArray(value.counterfactuals)
    && value.counterfactuals.every((item: unknown) => record(item)
      && nonEmpty(item.policy)
      && finite(item.minimumDirectionalEdge)
      && finite(item.minimumReturnOnRisk)
      && Number.isInteger(item.eligibleNow) && Number(item.eligibleNow) >= 0)
    && Array.isArray(value.managementShadow)
    && Array.isArray(value.pendingOrders)
    && value.pendingOrders.every((item: unknown) => record(item)
      && nonEmpty(item.orderId)
      && nonEmpty(item.symbol)
      && ['SUBMITTED', 'ACKNOWLEDGED', 'PARTIALLY_FILLED'].includes(String(item.state)))
    && Array.isArray(operator.supportedCommands)
    && operator.supportedCommands.every(nonEmpty)
    && (operator.authority === 'READ_ONLY' || operator.authority === 'AUDITED_SIM_OPERATIONS')
    && nonEmptyOrNull(operator.endpoint)
  return ok ? null : 'contract'
}

function flightControl(value: unknown): boolean {
  if (!record(value) || !record(value.activeProfile) || !record(value.commandedProfile)
    || !record(value.activeProfile.setpoints) || !record(value.commandedProfile.setpoints)) return false
  const safety = new Set(['NOMINAL', 'DEGRADED', 'HALT', 'RECOVERY'])
  const mission = new Set(['STANDBY', 'SEARCH', 'TREND_ATTACK', 'RANGE_HARVEST', 'LONG_CONVEXITY', 'MANAGE_ONLY'])
  const authority = new Set(['ADVISORY', 'BOUNDED_SIM'])
  const intent = new Set(['CAPITAL_PRESERVATION', 'BALANCED', 'OPPORTUNITY_CAPTURE', 'RESEARCH'])
  const styles = new Set(['DISABLED', 'RESTING_LIMIT', 'BOUNDED_MARKETABLE_LIMIT'])
  const setpoints = value.activeProfile.setpoints
  return value.schemaVersion === 1
    && nonEmpty(value.policyVersion)
    && authority.has(String(value.authority))
    && intent.has(String(value.operatorIntent))
    && validTimestamp(value.observedAt)
    && safety.has(String(value.safetyMode))
    && safety.has(String(value.commandedSafetyMode))
    && mission.has(String(value.missionMode))
    && mission.has(String(value.commandedMissionMode))
    && nonEmpty(value.activeProfile.profileId)
    && nonEmpty(value.activeProfile.profileHash)
    && styles.has(String(setpoints.entryStyle))
    && finite(setpoints.sizeMultiplier)
    && Number(setpoints.sizeMultiplier) >= 0 && Number(setpoints.sizeMultiplier) <= 1
    && finite(setpoints.minimumExpectedPnl) && Number(setpoints.minimumExpectedPnl) >= 0
    && finite(setpoints.minimumReturnOnRisk) && Number(setpoints.minimumReturnOnRisk) >= 0
    && finite(setpoints.minimumFillProbability)
    && Array.isArray(setpoints.allowedStrategyFamilies)
    && setpoints.allowedStrategyFamilies.every(nonEmpty)
    && typeof value.applied === 'boolean'
    && typeof value.transitionPending === 'boolean'
    && Number.isInteger(value.confirmationFrames) && Number(value.confirmationFrames) >= 0
    && Array.isArray(value.reasonCodes) && value.reasonCodes.every(nonEmpty)
    && nonEmpty(value.nextCondition)
    && Array.isArray(value.interlocks)
    && Array.isArray(value.recentTransitions)
    && value.brokerWriteCapability === 'NONE'
}

function sensorHeader(value: unknown): boolean {
  if (!record(value) || !record(value.evidence)) return false
  const evidence = value.evidence
  const tags = new Set(['REAL', 'PROXY', 'MISSING'])
  const evidenceKeys = [
    'ivRank', 'ivMinusHv', 'liquidity', 'earnings', 'macro',
    'dailyTrend', 'momentumAtr', 'indexContext', 'vix', 'tradability',
  ]
  return nonEmpty(value.version)
    && nonEmpty(value.selectorVersion)
    && nonEmpty(value.symbol)
    && validTimestamp(value.asOf)
    && (value.metricsCachedAt === null || validTimestamp(value.metricsCachedAt))
    && typeof value.metricsFresh === 'boolean'
    && nonEmpty(value.direction)
    && finite(value.directionScore)
    && nonEmpty(value.volLevel)
    && nonEmpty(value.volTrend)
    && nonEmpty(value.event)
    && typeof value.tradable === 'boolean'
    && typeof value.shock === 'boolean'
    && finite(value.sizeMult)
    && typeof value.noTrade === 'boolean'
    && (value.primaryTemplateId === null || nonEmpty(value.primaryTemplateId))
    && (value.alternateTemplateId === null || nonEmpty(value.alternateTemplateId))
    && evidenceKeys.every((key) => tags.has(String(evidence[key])))
    && Array.isArray(value.reasons)
    && value.reasons.every(nonEmpty)
}

function fastEntry(value: unknown): boolean {
  if (value === undefined) return true
  if (!record(value)
    || !nonEmpty(value.runtimeVersion)
    || !['SIM_LEARNING_ACTIVE', 'QUALIFIED_SIM_ACTIVE'].includes(String(value.activationState))
    || (value.auditMode !== undefined && !['RAM_JOURNAL', 'DISCARD_AFTER_DECISION'].includes(String(value.auditMode)))
    || !nonEmpty(value.authority)
    || !Array.isArray(value.oiLandscapeSymbols)
    || !value.oiLandscapeSymbols.every(nonEmpty)
    || !record(value.blockReasons)
    || !Object.entries(value.blockReasons).every(([reason, count]) => nonEmpty(reason) && Number.isInteger(count) && Number(count) >= 0)
    || !Array.isArray(value.decisionTraces)
    || !value.decisionTraces.every(decisionTrace)
    || typeof value.warmBuildInFlight !== 'boolean') return false
  const counts = ['armed', 'staged', 'blocked', 'warmBuildFailures', 'pendingTraceAudits', 'traceAuditOverflows', 'fireDecisions', 'shadowEligible', 'simSubmissions']
  const optionalMetrics = ['medianRawCrossingToQualifiedMs', 'p95IngestToDecisionMs', 'p99HotEvaluationMicros', 'p95DecisionToSubmitMs']
  const focus = value.focus
  return counts.every((key) => Number.isInteger(value[key]) && Number(value[key]) >= 0)
    && optionalMetrics.every((key) => value[key] === null || (Number.isInteger(value[key]) && Number(value[key]) >= 0))
    && (value.magazineGeneration === null || nonEmpty(value.magazineGeneration))
    && (value.magazineBuiltAt === null || validTimestamp(value.magazineBuiltAt))
    && (focus === null || (record(focus)
      && Array.isArray(focus.watch) && focus.watch.every(nonEmpty)
      && Array.isArray(focus.hot) && focus.hot.every(nonEmpty)
      && Array.isArray(focus.attack) && focus.attack.every(nonEmpty)
      && nonEmpty(focus.allocator_version)))
}

function decisionTraceFact(value: unknown): boolean {
  return record(value)
    && nonEmpty(value.name)
    && (value.observed === null || finite(value.observed))
    && (value.required === null || finite(value.required))
    && (value.unit === null || nonEmpty(value.unit))
    && (value.value === null || nonEmpty(value.value))
}

function decisionTraceBlocker(value: unknown): boolean {
  if (!record(value)) return false
  return nonEmpty(value.code)
    && ['SYSTEM', 'DATA', 'ATTENTION', 'WARM', 'POLICY', 'TRIGGER', 'FIRE', 'RISK', 'EXECUTION'].includes(String(value.class))
    && ['SYSTEM', 'ATTENTION', 'WARM', 'WAVE', 'FIRE', 'EXECUTION', 'POSITION'].includes(String(value.lane))
    && ['SOURCE_HEALTH', 'DISCOVERED', 'WATCHED', 'HOT', 'ATTACK', 'CANDIDATE_BUILT', 'STAGED', 'ARMED', 'WAVE_DETECTED', 'TRIGGERED', 'FIRE_ELIGIBLE', 'SUBMITTED', 'FILLED', 'MANAGED', 'CLOSED'].includes(String(value.stage))
    && Array.isArray(value.facts) && value.facts.every(decisionTraceFact)
    && (value.retryCondition === null || nonEmpty(value.retryCondition))
    && (value.sourceId === null || nonEmpty(value.sourceId))
    && nonEmpty(value.policyVersion)
}

function decisionTraceStage(value: unknown): boolean {
  if (!record(value)) return false
  return ['SYSTEM', 'ATTENTION', 'WARM', 'WAVE', 'FIRE', 'EXECUTION', 'POSITION'].includes(String(value.lane))
    && ['SOURCE_HEALTH', 'DISCOVERED', 'WATCHED', 'HOT', 'ATTACK', 'CANDIDATE_BUILT', 'STAGED', 'ARMED', 'WAVE_DETECTED', 'TRIGGERED', 'FIRE_ELIGIBLE', 'SUBMITTED', 'FILLED', 'MANAGED', 'CLOSED'].includes(String(value.stage))
    && ['NOT_REACHED', 'WAITING', 'READY', 'PASSED', 'BLOCKED', 'TERMINAL'].includes(String(value.status))
    && validTimestamp(value.enteredAt)
    && validTimestamp(value.lastEvaluatedAt)
    && (value.exitedAt === null || validTimestamp(value.exitedAt))
    && Array.isArray(value.reasonCodes) && value.reasonCodes.every(nonEmpty)
    && Array.isArray(value.facts) && value.facts.every(decisionTraceFact)
    && Array.isArray(value.sourceIds) && value.sourceIds.every(nonEmpty)
    && nonEmpty(value.policyVersion)
}

function decisionCandidateTrace(value: unknown): boolean {
  if (!record(value)) return false
  return nonEmpty(value.stagedCandidateId)
    && (value.armedTicketId === null || nonEmpty(value.armedTicketId))
    && nonEmpty(value.direction)
    && nonEmpty(value.structure)
    && ['ARMED', 'STAGED', 'BLOCKED', 'EXPIRED'].includes(String(value.state))
    && (value.quoteAgeMs === null || finite(value.quoteAgeMs))
    && (value.greeksAgeMs === null || finite(value.greeksAgeMs))
    && finite(value.considerAgeMs)
    && finite(value.expectedNetEdge)
    && Array.isArray(value.blockers) && value.blockers.every(decisionTraceBlocker)
    && (value.primaryBlocker === null || decisionTraceBlocker(value.primaryBlocker))
}

function decisionTrace(value: unknown): boolean {
  if (!record(value) || !record(value.lineage) || !record(value.policyVersions)) return false
  const lineage = value.lineage
  const lineageKeys = [
    'sourceSnapshotId', 'actionSnapshotId', 'waveId', 'magazineGenerationId',
    'stagedCandidateId', 'armedTicketId', 'hotTriggerId', 'fireDecisionId',
    'candidateId', 'orderId', 'positionId',
  ]
  return value.schemaVersion === 1
    && nonEmpty(value.symbol)
    && validTimestamp(value.observedAt)
    && nonEmpty(value.disposition)
    && Array.isArray(value.stages) && value.stages.every(decisionTraceStage)
    && Array.isArray(value.recentTransitions) && value.recentTransitions.every(decisionTraceStage)
    && Array.isArray(value.candidates) && value.candidates.every(decisionCandidateTrace)
    && Array.isArray(value.blockers) && value.blockers.every(decisionTraceBlocker)
    && (value.primaryBlocker === null || decisionTraceBlocker(value.primaryBlocker))
    && nonEmpty(value.nextCondition)
    && lineageKeys.every((key) => lineage[key] === null || nonEmpty(lineage[key]))
    && Object.entries(value.policyVersions).every(([key, item]) => nonEmpty(key) && nonEmpty(item))
    && typeof value.traceComplete === 'boolean'
    && nonEmpty(value.authority)
}

function forecastTrade(value: unknown): boolean {
  if (value === undefined) return true
  if (!record(value) || !record(value.ranking)) return false
  const ranking = value.ranking
  return nonEmpty(value.version)
    && finite(value.profitTargetReturnOnRisk) && Number(value.profitTargetReturnOnRisk) > 0
    && finite(value.stopLossReturnOnRisk) && Number(value.stopLossReturnOnRisk) < 0
    && Number.isInteger(value.holdFloorSeconds) && Number(value.holdFloorSeconds) > 0
    && Number.isInteger(value.holdCeilingSeconds)
    && Number(value.holdCeilingSeconds) >= Number(value.holdFloorSeconds)
    && Number.isInteger(value.invalidationMarks) && Number(value.invalidationMarks) >= 1
    && (value.invalidationGraceSeconds === undefined
      || (Number.isInteger(value.invalidationGraceSeconds) && Number(value.invalidationGraceSeconds) >= 0))
    && probability(ranking.expectedValue)
    && probability(ranking.directionalEdge)
    && probability(ranking.returnOnRisk)
    && probability(ranking.liquidity)
}

function simExecutionShape(value: unknown): boolean {
  if (!record(value)) return false
  return finite(value.minimumReturnOnRisk)
    && (value.minimumExpectedPnl === undefined || finite(value.minimumExpectedPnl))
    && finite(value.minimumLiquidityScore)
    && Number.isInteger(value.maximumFillUncertaintyBps)
    && finite(value.maximumCandidateLoss)
    && finite(value.maximumTotalDefinedRisk)
    && Number.isInteger(value.maximumOpenPositions)
    && Number.isInteger(value.maximumDailySelectedOrders)
    && finite(value.maximumDailyLoss)
    && Number.isInteger(value.symbolCooldownSeconds)
    && (value.minimumEntryStopHeadroomReturnOnRisk === undefined
      || (finite(value.minimumEntryStopHeadroomReturnOnRisk)
        && Number(value.minimumEntryStopHeadroomReturnOnRisk) > 0))
    && (value.effectiveMinimumEntryLiquidationReturnOnRisk === undefined
      || finite(value.effectiveMinimumEntryLiquidationReturnOnRisk))
}

function teacher(value: unknown): boolean {
  if (value === undefined) return true
  if (!record(value) || !Array.isArray(value.activeLessons) || !nonEmpty(value.version)) return false
  return value.activeLessons.every((item: unknown) => record(item)
    && nonEmpty(item.lessonId)
    && validTimestamp(item.issuedAt)
    && nonEmpty(item.issuer)
    && nonEmpty(item.reason)
    && nonEmpty(item.kind))
}

function overlay(value: unknown): boolean {
  if (value === undefined) return true
  if (!record(value) || typeof value.present !== 'boolean') return false
  return (value.authority === undefined || nonEmpty(value.authority))
    && (value.appliedAt === undefined || validTimestamp(value.appliedAt))
    && (value.commandId === undefined || nonEmpty(value.commandId))
    && (value.reason === undefined || nonEmpty(value.reason))
    && (value.fields === undefined || overlayFields(value.fields))
}

function overlayFields(value: unknown): boolean {
  if (!record(value)) return false
  if (value.forecastTrade === undefined) return true
  if (!record(value.forecastTrade)) return false
  const trade = value.forecastTrade
  if (trade.ranking !== undefined) return forecastTrade(trade)
  return trade.invalidationGraceSeconds === undefined
    || (Number.isInteger(trade.invalidationGraceSeconds) && Number(trade.invalidationGraceSeconds) >= 0)
}

function compatibilityPopulation(value: unknown): boolean {
  if (value === undefined) return true
  if (!record(value)) return false
  const counts = ['submitted', 'filled', 'completed', 'open', 'pending']
  return nonEmpty(value.authority)
    && nonEmpty(value.policyVersion)
    && nonEmpty(value.samplingPolicy)
    && counts.every((key) => Number.isInteger(value[key]) && Number(value[key]) >= 0)
}

function admissionExplorationPopulation(value: unknown): boolean {
  if (value === undefined) return true
  return compatibilityPopulation(value)
    && record(value)
    && Number.isInteger(value.censored) && Number(value.censored) >= 0
    && (value.trigger === undefined || nonEmpty(value.trigger))
    && (value.maximumOpenOrPending === undefined || (Number.isInteger(value.maximumOpenOrPending) && Number(value.maximumOpenOrPending) > 0))
    && (value.maximumCandidatesPerFrame === undefined || (Number.isInteger(value.maximumCandidatesPerFrame) && Number(value.maximumCandidatesPerFrame) > 0))
    && (value.maximumPairsPerFrame === undefined || (Number.isInteger(value.maximumPairsPerFrame) && Number(value.maximumPairsPerFrame) > 0))
    && (value.maximumCellsPerLayer === undefined || (Number.isInteger(value.maximumCellsPerLayer) && Number(value.maximumCellsPerLayer) > 0))
    && (value.checkpointHorizonsSeconds === undefined || (Array.isArray(value.checkpointHorizonsSeconds)
      && value.checkpointHorizonsSeconds.length > 0
      && value.checkpointHorizonsSeconds.every((item) => Number.isInteger(item) && Number(item) > 0)))
    && (value.pairsSubmitted === undefined || (Number.isInteger(value.pairsSubmitted) && Number(value.pairsSubmitted) >= 0))
    && (value.pairsFilled === undefined || (Number.isInteger(value.pairsFilled) && Number(value.pairsFilled) >= 0))
    && (value.pendingPairFragments === undefined || (Number.isInteger(value.pendingPairFragments) && Number(value.pendingPairFragments) >= 0))
    && (value.rawOutcomesPersisted === undefined || (Number.isInteger(value.rawOutcomesPersisted) && Number(value.rawOutcomesPersisted) >= 0))
    && (value.onlineLearner === undefined || onlineExplorationLearner(value.onlineLearner))
    && ['SHADOW_ONLY_COLLECTING_EVIDENCE', 'REVIEW_ELIGIBLE', 'RETIRED_LEGACY_ADMISSION_RESEARCH_ONLY', 'RAM_ONLY_RESEARCH_NO_EXECUTION_AUTHORITY'].includes(String(value.promotionState))
}

function onlineExplorationLearner(value: unknown): boolean {
  if (!record(value) || !record(value.cells)) return false
  const counts = ['completed', 'wins', 'losses', 'breakeven']
  const pairCounts = ['pairsCompleted', 'pairCheckpointsCompleted', 'checkpointOutcomesDiscarded', 'primaryProfitable', 'mirrorProfitable', 'bothProfitable', 'bothLost', 'neitherProfitable', 'primaryRelativeWins', 'mirrorRelativeWins', 'relativeTies']
  const pairCellCounts = ['completed', 'primaryProfitable', 'mirrorProfitable', 'bothProfitable', 'bothLost', 'neitherProfitable', 'primaryRelativeWins', 'mirrorRelativeWins', 'relativeTies']
  return Number.isInteger(value.schemaVersion) && Number(value.schemaVersion) > 0
    && nonEmpty(value.policyVersion)
    && nonEmpty(value.authority)
    && Number.isInteger(value.rawOutcomesDiscarded) && Number(value.rawOutcomesDiscarded) >= 0
    && pairCounts.every((key) => value[key] === undefined || (Number.isInteger(value[key]) && Number(value[key]) >= 0))
    && Object.values(value.cells).every((cell) => record(cell)
      && counts.every((key) => Number.isInteger(cell[key]) && Number(cell[key]) >= 0)
      && finite(cell.realizedPnlMicros)
      && finite(cell.realizedReturnOnRiskSum))
    && (value.pairCells === undefined || (record(value.pairCells)
      && Object.values(value.pairCells).every((cell) => record(cell)
        && pairCellCounts.every((key) => Number.isInteger(cell[key]) && Number(cell[key]) >= 0)
        && finite(cell.primaryRealizedPnlMicros)
        && finite(cell.mirrorRealizedPnlMicros)
        && finite(cell.pairNetPnlMicros))))
    && (value.hierarchicalCells === undefined || (record(value.hierarchicalCells)
      && Object.values(value.hierarchicalCells).every((cell) => record(cell)
        && pairCellCounts.every((key) => Number.isInteger(cell[key]) && Number(cell[key]) >= 0)
        && finite(cell.primaryRealizedPnlMicros)
        && finite(cell.mirrorRealizedPnlMicros)
        && finite(cell.pairNetPnlMicros)
        && finite(cell.primaryRealizedReturnOnRiskSum)
        && finite(cell.mirrorRealizedReturnOnRiskSum))))
}

function forecastAcceptance(value: unknown, predictionId: string | null): boolean {
  if (!record(value) || !record(value.components)) return false
  const dispositions = new Set(['ACCEPTED_CALIBRATED', 'ACCEPTED_UNCALIBRATED', 'ABSTAIN'])
  const archetypes = new Set(['STRONG_BULLISH', 'MODERATE_BULLISH', 'NEUTRAL', 'MODERATE_BEARISH', 'STRONG_BEARISH', 'UNCERTAIN'])
  const authorities = new Set(['RESEARCH_ACCEPTED_UNCALIBRATED', 'CALIBRATED_FORECAST_ACCEPTED', 'STRIKE_GATE_ELIGIBLE', 'ABSTAIN'])
  const componentsValid = probability(value.components.directionEdge)
    && probability(value.components.calibration)
    && probability(value.components.modelConsensus)
    && probability(value.components.regimeConfidence)
    && probability(value.components.dataQuality)
  if (!componentsValid || !probability(value.overallScore) || !probability(value.minimumScore)) return false
  const weightedScore = 0.25 * Number(value.components.directionEdge)
    + 0.25 * Number(value.components.calibration)
    + 0.20 * Number(value.components.modelConsensus)
    + 0.15 * Number(value.components.regimeConfidence)
    + 0.15 * Number(value.components.dataQuality)
  const disposition = String(value.disposition)
  return nonEmpty(value.acceptanceId)
    && predictionId !== null
    && value.forecastId === predictionId
    && Number.isInteger(value.horizonSeconds)
    && Number(value.horizonSeconds) > 0
    && nonEmpty(value.policyVersion)
    && dispositions.has(disposition)
    && (value.authority === undefined || authorities.has(String(value.authority)))
    && (value.researchEligible === undefined || typeof value.researchEligible === 'boolean')
    && (value.strikeGateEligible === undefined || typeof value.strikeGateEligible === 'boolean')
    && (value.strikeGateEligible !== true || value.authority === 'STRIKE_GATE_ELIGIBLE')
    && archetypes.has(String(value.archetype))
    && Math.abs(Number(value.overallScore) - weightedScore) <= 1e-6
    && (!disposition.startsWith('ACCEPTED_') || Number(value.overallScore) >= Number(value.minimumScore))
    && Array.isArray(value.reasonCodes)
    && value.reasonCodes.every(nonEmpty)
}

function structureAdvice(value: unknown, predictionId: string | null): value is ForecastStructureAdviceView {
  if (!record(value) || !record(value.servedEvidence)) return false
  const kinds = new Set(['LONG_CALL', 'LONG_PUT', 'BULL_CALL_DEBIT', 'BULL_PUT_CREDIT', 'BEAR_PUT_DEBIT', 'BEAR_CALL_CREDIT', 'NONE'])
  const archetypes = new Set(['STRONG_BULLISH', 'MODERATE_BULLISH', 'NEUTRAL', 'MODERATE_BEARISH', 'STRONG_BEARISH', 'UNCERTAIN'])
  const advice = value as unknown as ForecastStructureAdviceView
  const closed = advice.gate === 'EXPRESSIONS_CLOSED'
  const policyVersions = new Set([
    'TASTYCAST_STRUCTURE_ADVICE_V1',
    'TASTYCAST_STRUCTURE_ADVICE_V2',
    'TASTYCAST_STRUCTURE_ADVICE_V3_MAGAZINE_STAGING',
  ])
  if (advice.schemaVersion !== 1
    || !policyVersions.has(String(advice.policyVersion))
    || advice.authority !== 'SHADOW_STRUCTURE_ADVICE_NO_EXECUTION_AUTHORITY'
    || !nonEmpty(advice.forecastId)
    || (predictionId !== null && advice.forecastId !== predictionId)
    || !Number.isInteger(advice.horizonSeconds)
    || Number(advice.horizonSeconds) <= 0
    || !archetypes.has(String(advice.archetype))
    || !kinds.has(String(advice.advisedKind))
    || (advice.alternateKind !== null && !kinds.has(String(advice.alternateKind)))
    || (advice.gate !== 'EXPRESSIONS_OPEN' && advice.gate !== 'EXPRESSIONS_CLOSED')
    || (closed && advice.advisedKind !== 'NONE')
    || !Array.isArray(advice.reasonCodes)
    || !advice.reasonCodes.every(nonEmpty)
    || !probability(advice.servedEvidence.probabilityUp)
    || !probability(advice.servedEvidence.directionEdge)
    || !probabilityOrNull(advice.servedEvidence.upsideTouch)
    || !probabilityOrNull(advice.servedEvidence.downsideTouch)
    || !nonEmpty(advice.servedEvidence.regime)
    || !Array.isArray(advice.v4Notes)
    || !advice.v4Notes.every((note) => record(note) && nonEmpty(note.modelId) && nonEmpty(note.note))) {
    return false
  }
  return true
}

function runState(value: unknown): boolean {
  if (!record(value)) return false
  const states = new Set(['RUN_UP', 'RUN_DOWN', 'NONE'])
  const regimes = new Set(['TREND_UP', 'TREND_DOWN', 'MEAN_REVERTING', 'HIGH_VOLATILITY', 'LOW_VOLATILITY', 'EVENT_SHOCK', 'CHOP'])
  return value.policyVersion === 'TASTY6_RUN_DETECTOR_V1'
    && states.has(String(value.state))
    && Array.isArray(value.reasonCodes)
    && value.reasonCodes.every(nonEmpty)
    && regimes.has(String(value.regime))
    && (value.momentumExpectedReturn === null || finite(value.momentumExpectedReturn))
    && Number.isInteger(value.horizonSeconds)
    && Number(value.horizonSeconds) > 0
}

function tastycast(value: unknown, expectedSymbol: string): boolean {
  return tastycastBreakReason(value, expectedSymbol) === null
}

function tastycastBreakReason(value: unknown, expectedSymbol: string): string | null {
  if (!record(value)) return 'record'
  const regimes = new Set(['TREND_UP', 'TREND_DOWN', 'MEAN_REVERTING', 'HIGH_VOLATILITY', 'LOW_VOLATILITY', 'EVENT_SHOCK', 'CHOP'])
  const qualities = new Set(['HIGH', 'MEDIUM', 'LOW', 'ABSTAIN'])
  if (!nonEmpty(value.forecastId)) return 'forecastId'
  if (value.symbol !== expectedSymbol) return 'symbol'
  if (!validTimestamp(value.decisionTimestamp)) return 'decisionTimestamp'
  if (!nonEmpty(value.sourceSnapshotId)) return 'sourceSnapshotId'
  if (!validTimestamp(value.sourcePriceTimestamp)) return 'sourcePriceTimestamp'
  if (!finite(value.sourcePrice) || value.sourcePrice <= 0) return 'sourcePrice'
  if (!nonnegativeInteger(value.sourceSampleCount)) return 'sourceSampleCount'
  if (!finite(value.sourceAgeMs) || value.sourceAgeMs < 0) return 'sourceAgeMs'
  if (!regimes.has(String(value.regime))) return 'regime'
  if (!probability(value.regimeConfidence)) return 'regimeConfidence'
  if (!qualities.has(String(value.quality))) return 'quality'
  if (!nonEmpty(value.qualityReason)) return 'qualityReason'
  if (!nonEmpty(value.ensembleVersion)) return 'ensembleVersion'
  if (!nonEmpty(value.weightPolicyVersion)) return 'weightPolicyVersion'
  if (!nonEmpty(value.calibrationVersion)) return 'calibrationVersion'
  if (value.calibrationSnapshotId !== undefined && !nonEmpty(value.calibrationSnapshotId)) return 'calibrationSnapshotId'
  if (value.barrierSurface !== undefined && !barrierSurface(value.barrierSurface)) return 'barrierSurface'
  if (value.strikeMap !== undefined && (!Array.isArray(value.strikeMap) || !value.strikeMap.every(strikeCrossing))) return 'strikeMap'
  if (!Array.isArray(value.horizons) || value.horizons.length === 0) return 'horizons'
  const horizonOk = value.horizons.every((candidate) => {
    if (!record(candidate)
      || !Number.isInteger(candidate.horizonSeconds) || Number(candidate.horizonSeconds) <= 0
      || !probability(candidate.probabilityUp)
      || !finite(candidate.expectedReturn)
      || !finite(candidate.expectedPrice) || candidate.expectedPrice <= 0
      || !probability(candidate.directionAgreement)
      || !finite(candidate.forecastDispersion) || candidate.forecastDispersion < 0
      || !Array.isArray(candidate.path) || !candidate.path.every(forecastPoint)
      || !Array.isArray(candidate.members)
      || (candidate.calibration !== undefined && !tastycastCalibration(candidate.calibration))) return false
    const activeWeight = candidate.members.reduce((sum: number, member: unknown) => {
      if (!record(member)
        || !nonEmpty(member.model)
        || !nonEmpty(member.modelVersion)
        || (member.status !== 'ACTIVE' && member.status !== 'UNAVAILABLE')
        || !nonEmptyOrNull(member.reason)
        || !probabilityOrNull(member.probabilityUp)
        || !finiteOrNull(member.expectedReturn)
        || !finiteOrNull(member.returnSigma)
        || !finite(member.weight) || member.weight < 0 || member.weight > 1) return Number.NaN
      return sum + member.weight
    }, 0)
    return Number.isFinite(activeWeight) && Math.abs(activeWeight - 1) < 1e-6
  })
  return horizonOk ? null : 'horizons'
}

function barrierProbability(value: unknown): boolean {
  return record(value)
    && Number.isInteger(value.horizonSeconds)
    && Number(value.horizonSeconds) > 0
    && probability(value.probabilityTouch)
    && probability(value.probabilityTerminalCross)
    && Number(value.probabilityTouch) >= Number(value.probabilityTerminalCross)
}

function barrierChallenger(value: unknown): boolean {
  if (!record(value)
    || value.authority !== 'SHADOW_ONLY_UNCALIBRATED'
    || !nonEmpty(value.modelVersion)
    || !nonnegativeInteger(value.episodeCount)
    || Number(value.episodeCount) === 0
    || !Array.isArray(value.probabilities)
    || value.probabilities.length === 0
    || !value.probabilities.every(barrierProbability)
    || !nonnegativeOrNull(value.touchTimeP25Seconds)
    || !nonnegativeOrNull(value.touchTimeP50Seconds)
    || !nonnegativeOrNull(value.touchTimeP75Seconds)) return false
  const probabilities = value.probabilities as Array<Record<string, unknown>>
  return probabilities.every((item, index) => index === 0
    || Number(item.probabilityTouch) >= Number(probabilities[index - 1]?.probabilityTouch))
}

function barrierForecast(value: unknown): boolean {
  if (!record(value)
    || (value.side !== 'UPSIDE' && value.side !== 'DOWNSIDE')
    || !finite(value.price) || Number(value.price) <= 0
    || !finite(value.normalizedDistance) || Number(value.normalizedDistance) <= 0
    || !Array.isArray(value.probabilities)
    || value.probabilities.length === 0
    || !value.probabilities.every(barrierProbability)
    || !nonnegativeOrNull(value.touchTimeP25Seconds)
    || !nonnegativeOrNull(value.touchTimeP50Seconds)
    || !nonnegativeOrNull(value.touchTimeP75Seconds)
    || (value.challenger !== undefined && !barrierChallenger(value.challenger))) return false
  const probabilities = value.probabilities as Array<Record<string, unknown>>
  return probabilities.every((item, index) => index === 0
    || Number(item.probabilityTouch) >= Number(probabilities[index - 1]?.probabilityTouch))
}

function barrierSurface(value: unknown): boolean {
  if (!record(value)
    || !nonEmpty(value.version)
    || value.authority !== 'ANALYTICAL_BASELINE_UNCALIBRATED'
    || !Number.isInteger(value.referenceHorizonSeconds)
    || Number(value.referenceHorizonSeconds) <= 0
    || !finite(value.referenceVolatility)
    || Number(value.referenceVolatility) <= 0
    || !Array.isArray(value.barriers)
    || value.barriers.length === 0
    || !value.barriers.every(barrierForecast)) return false
  for (const side of ['UPSIDE', 'DOWNSIDE']) {
    const barriers = (value.barriers as Array<Record<string, unknown>>)
      .filter((barrier) => barrier.side === side)
      .sort((left, right) => Number(left.normalizedDistance) - Number(right.normalizedDistance))
    for (let index = 1; index < barriers.length; index += 1) {
      const nearer = barriers[index - 1]?.probabilities as Array<Record<string, unknown>>
      const farther = barriers[index]?.probabilities as Array<Record<string, unknown>>
      if (nearer.some((item, probabilityIndex) => Number(item.probabilityTouch) < Number(farther[probabilityIndex]?.probabilityTouch))) return false
    }
  }
  return true
}

function strikeCrossing(value: unknown): boolean {
  return record(value)
    && finite(value.strike) && Number(value.strike) > 0
    && (value.side === 'UPSIDE' || value.side === 'DOWNSIDE')
    && finite(value.normalizedDistance) && Number(value.normalizedDistance) >= 0
    && Array.isArray(value.probabilities)
    && value.probabilities.length > 0
    && value.probabilities.every(barrierProbability)
    && nonnegativeOrNull(value.touchTimeP25Seconds)
    && nonnegativeOrNull(value.touchTimeP50Seconds)
    && nonnegativeOrNull(value.touchTimeP75Seconds)
    && value.authority === 'ANALYTICAL_BASELINE_UNCALIBRATED'
    && nonEmpty(value.modelVersion)
    && (value.challenger === undefined || barrierChallenger(value.challenger))
}

function tastycastCalibration(value: unknown): boolean {
  if (!record(value)) return false
  return nonEmpty(value.version)
    && (value.status === 'WARMING' || value.status === 'ACTIVE')
    && nonnegativeInteger(value.sampleSize)
    && Number.isInteger(value.minimumSamples)
    && Number(value.minimumSamples) >= 10
    && probabilityOrNull(value.trailingRaw80Coverage)
    && probabilityOrNull(value.trailingServed80Coverage)
    && probabilityOrNull(value.trailingRaw50Coverage)
    && probabilityOrNull(value.trailingServed50Coverage)
    && nonnegativeOrNull(value.calibrated80HalfWidth)
    && nonnegativeOrNull(value.calibrated50HalfWidth)
    && (value.status !== 'ACTIVE'
      || (Number(value.sampleSize) >= Number(value.minimumSamples)
        && value.calibrated80HalfWidth !== null
        && value.calibrated50HalfWidth !== null))
}

function optionReference(value: unknown): value is OptionReferenceView {
  if (!record(value)) return false
  const reference = value as unknown as OptionReferenceView
  return nonEmpty(reference.contractId)
    && optionSides.has(reference.side)
    && finite(reference.strike)
    && reference.strike > 0
    && /^\d{4}-\d{2}-\d{2}$/.test(reference.expiration)
    && validTimestamp(reference.capturedAt)
}

function researchReport(value: unknown): value is ResearchReportView {
  if (!record(value)) return false
  const report = value as unknown as ResearchReportView
  return report.schema_version === 1
    && (report.status === 'BUILD_10_RESEARCH_COMPLETE'
      || report.status === 'LIVE_SESSION_RESEARCH_UNVALIDATED')
    && nonEmpty(report.experiment_name)
    && /^[a-fA-F0-9]{64}$/.test(report.source_sha256)
    && nonEmpty(report.code_version)
    && /^[a-fA-F0-9]{64}$/.test(report.config_hash)
    && nonEmpty(report.cost_model_version)
    && nonEmpty(report.fill_policy_version)
    && nonnegativeInteger(report.observations)
    && researchLedger(report)
    && (report.strike_model_evidence === undefined
      || report.strike_model_evidence === null
      || strikeModelEvidence(report.strike_model_evidence))
    && Array.isArray(report.metrics)
    && report.metrics.length > 0
    && report.metrics.every(researchMetric)
    && report.metrics.reduce((sum, metric) => sum + metric.observations, 0) === report.observations
    && unique(report.metrics.map((metric) => metric.population))
}

function v4ForecastCenter(value: unknown, expectedSymbol: string): value is V4ForecastCenterView {
  if (!record(value) || !record(value.skill) || !record(value.campaign)) return false
  const center = value as unknown as V4ForecastCenterView
  const modelIds = new Set(['A0', 'A1', 'A2', 'A3', 'A4', 'A5'])
  const statuses = new Set(['AVAILABLE', 'UNAVAILABLE'])
  const skillStatuses = new Set(['INSUFFICIENT', 'WARMING', 'REVIEWABLE'])
  if (center.schemaVersion !== 1
    || center.status !== 'RESEARCH_ONLY'
    || center.authority !== 'RESEARCH_ONLY_NO_PROMOTION_AUTHORITY'
    || center.pruningAuthorized !== false
    || center.liveTradingAuthority !== 'NONE'
    || !validTimestamp(center.generatedAt)
    || (center.symbol !== null && center.symbol !== expectedSymbol)
    || (center.decisionTimestamp !== null && !validTimestamp(center.decisionTimestamp))
    || (center.parentForecastId !== null && !nonEmpty(center.parentForecastId))
    || !Number.isInteger(center.horizonSeconds)
    || Number(center.horizonSeconds) <= 0
    || !Array.isArray(center.models)
    || center.models.length !== 6
    || !center.models.every((model) => record(model)
      && modelIds.has(String(model.modelId))
      && nonEmpty(model.name)
      && statuses.has(String(model.status))
      && nonEmpty(model.authority)
      && probabilityOrNull(model.probabilityTouch)
      && (model.skillStatus === null || skillStatuses.has(String(model.skillStatus)))
      && nonnegativeOrNull(model.uniqueDays)
      && nonnegativeOrNull(model.sampleCount)
      && (model.meanBrier === null || (finite(model.meanBrier) && Number(model.meanBrier) >= 0))
      && (model.brierSkillVsBestIncumbent === null || finite(model.brierSkillVsBestIncumbent))
      && (model.bestIncumbentModelId === null || nonEmpty(model.bestIncumbentModelId)))
    || new Set(center.models.map((model) => model.modelId)).size !== 6
    || (center.competingRisk !== null && (!record(center.competingRisk)
      || !probability(center.competingRisk.targetFirst)
      || !probability(center.competingRisk.stopFirst)
      || !probability(center.competingRisk.neither)
      || Math.abs(Number(center.competingRisk.targetFirst)
        + Number(center.competingRisk.stopFirst)
        + Number(center.competingRisk.neither) - 1) > 1e-6))
    || (center.ivForecast !== null && (!record(center.ivForecast)
      || !finite(center.ivForecast.atmIvChange)
      || !finite(center.ivForecast.skewChange)))
    || (center.skill.trainingCutoffDate !== null && !/^\d{4}-\d{2}-\d{2}$/.test(center.skill.trainingCutoffDate))
    || (center.skill.evidenceDays !== null && !nonnegativeInteger(center.skill.evidenceDays))
    || typeof center.campaign.present !== 'boolean'
    || (center.campaign.campaignId !== null && !nonEmpty(center.campaign.campaignId))
    || (center.campaign.assignedLifecycle !== null && !nonEmpty(center.campaign.assignedLifecycle))
    || (center.campaign.eValue !== null && !(finite(center.campaign.eValue) && Number(center.campaign.eValue) >= 0))
    || (center.campaign.anytimeValidRejectNull !== null && typeof center.campaign.anytimeValidRejectNull !== 'boolean')
    || (center.campaign.brierSkillVsBest !== null && !finite(center.campaign.brierSkillVsBest))) return false
  return true
}

function discoveryUniverse(value: unknown): value is string[] {
  if (!Array.isArray(value) || value.length === 0 || value.length > 500) return false
  const seen = new Set<string>()
  return value.every((symbol) => {
    if (typeof symbol !== 'string' || !/^[A-Z][A-Z0-9.]{0,15}$/.test(symbol) || seen.has(symbol)) return false
    seen.add(symbol)
    return true
  })
}

function strikeModelEvidence(value: unknown): value is StrikeModelEvidenceView {
  if (!record(value)) return false
  const evidence = value as unknown as StrikeModelEvidenceView
  const comparisonGroups = evidence.comparison
  return evidence.schemaVersion === 1
    && evidence.status === 'V3_1_SHADOW_EVIDENCE'
    && evidence.authority === 'NO_PROMOTION_AUTHORITY'
    && validTimestamp(evidence.generatedAt)
    && (evidence.throughTradingDate === null || /^\d{4}-\d{2}-\d{2}$/.test(evidence.throughTradingDate))
    && nonnegativeInteger(evidence.evidenceDays)
    && nonnegativeInteger(evidence.minimumReviewDays)
    && nonnegativeInteger(evidence.challengerSamples)
    && record(comparisonGroups)
    && (comparisonGroups.overall === null || strikeModelComparison(comparisonGroups.overall))
    && [comparisonGroups.byDistance, comparisonGroups.byHorizon, comparisonGroups.bySide,
      comparisonGroups.byRegime, comparisonGroups.bySymbol, comparisonGroups.bySessionPhase]
      .every((group) => Array.isArray(group) && group.every(strikeModelComparison))
    && record(evidence.gridMacroBrier)
    && probabilityOrNull(evidence.gridMacroBrier.analytical)
    && probabilityOrNull(evidence.gridMacroBrier.challenger)
    && record(evidence.timeIntegratedBrier)
    && probabilityOrNull(evidence.timeIntegratedBrier.analytical)
    && probabilityOrNull(evidence.timeIntegratedBrier.challenger)
    && record(evidence.qualification)
    && typeof evidence.qualification.eligibleForCalibrationReview === 'boolean'
    && finite(evidence.qualification.requiredBrierSkillScore)
    && nonnegativeInteger(evidence.qualification.dayBlockBootstrapReplicates)
    && nonEmpty(evidence.qualification.confidenceRule)
    && finite(evidence.qualification.touchTimeMaeTolerance)
    && nonEmpty(evidence.qualification.note)
    && record(evidence.pruning)
    && nonnegativeInteger(evidence.pruning.compatibilitySamples)
    && nonnegativeInteger(evidence.pruning.rejectedCandidates)
    && nonnegativeInteger(evidence.pruning.maturedRejectedCandidates)
    && nonnegativeInteger(evidence.pruning.falseTouchPrunes)
    && probabilityOrNull(evidence.pruning.falseTouchPruneRate)
    && nonnegativeInteger(evidence.pruning.rejectedPositiveModeledEv)
    && probabilityOrNull(evidence.pruning.rejectedPositiveModeledEvRate)
    && nonnegativeInteger(evidence.pruning.realizedCounterfactualTrades)
    && nonnegativeInteger(evidence.pruning.realizedProfitableCounterfactuals)
    && evidence.pruning.realizedProfitableCounterfactuals <= evidence.pruning.realizedCounterfactualTrades
    && probabilityOrNull(evidence.pruning.realizedFalseEconomicPruneRate)
    && finite(evidence.pruning.realizedCounterfactualPnlMicros)
    && nonEmpty(evidence.pruning.counterfactualAuthority)
    && nonnegativeInteger(evidence.pruning.estimatedScenarioEvaluationsSaved)
    && nonnegativeInteger(evidence.pruning.estimatedComputeSavedMicros)
    && nonEmpty(evidence.pruning.estimateAuthority)
    && Array.isArray(evidence.hierarchyScoreBuckets)
    && evidence.hierarchyScoreBuckets.every((bucket) => record(bucket)
      && probability(bucket.minimumScore)
      && probability(bucket.maximumScore)
      && bucket.maximumScore >= bucket.minimumScore
      && nonnegativeInteger(bucket.samples)
      && nonnegativeInteger(bucket.wins)
      && bucket.wins <= bucket.samples
      && probabilityOrNull(bucket.winRate)
      && finiteOrNull(bucket.expectancyMicros)
      && finite(bucket.totalPnlMicros)
      && bucket.authority === 'SHADOW_ONLY_NO_EXECUTION_AUTHORITY'
      && bucket.population === 'CONDITIONAL_ON_SIM_SELECTION')
}

function strikeModelComparison(value: unknown): value is StrikeModelComparisonView {
  if (!record(value)) return false
  const comparison = value as unknown as StrikeModelComparisonView
  return nonEmpty(comparison.segment)
    && nonnegativeInteger(comparison.samples)
    && nonnegativeInteger(comparison.evidenceDays)
    && ['INSUFFICIENT', 'WARMING', 'REVIEWABLE'].includes(comparison.evidenceStatus)
    && probability(comparison.analyticalBrier)
    && probability(comparison.challengerBrier)
    && finiteOrNull(comparison.brierSkillScore)
    && finite(comparison.brierDelta)
    && finiteOrNull(comparison.brierDeltaCi95Lower)
    && finiteOrNull(comparison.brierDeltaCi95Upper)
    && finiteOrNull(comparison.analyticalTouchTimeMaeSeconds)
    && finiteOrNull(comparison.challengerTouchTimeMaeSeconds)
}

function researchLedger(report: ResearchReportView) {
  const fields = [report.filled_trades, report.daily_summaries, report.trades]
  if (fields.every((field) => field === undefined)) return true
  if (!nonnegativeInteger(report.filled_trades)
    || !Array.isArray(report.daily_summaries)
    || !Array.isArray(report.trades)
    || !report.daily_summaries.every(researchDailySummary)
    || !report.trades.every(researchTrade)
    || !unique(report.daily_summaries.map((summary) => summary.trading_date))
    || !unique(report.trades.map((trade) => trade.trade_id))
    || report.filled_trades !== report.trades.length
    || report.daily_summaries.reduce((sum, summary) => sum + summary.filled_trades, 0) !== report.trades.length) return false

  return report.daily_summaries.every((summary) => {
    const trades = report.trades!.filter((trade) => trade.trading_date === summary.trading_date)
    const completed = trades.filter((trade) => trade.status === 'CLOSED')
    return trades.length === summary.filled_trades
      && completed.length === summary.completed_trades
      && completed.filter((trade) => trade.pnl_micros !== null && trade.pnl_micros > 0).length === summary.wins
      && completed.reduce((sum, trade) => sum + (trade.pnl_micros ?? 0), 0) === summary.realized_pnl_micros
  })
}

function researchDailySummary(value: unknown): value is ResearchDailySummaryView {
  if (!record(value)) return false
  const summary = value as unknown as ResearchDailySummaryView
  return /^\d{4}-\d{2}-\d{2}$/.test(summary.trading_date)
    && nonnegativeInteger(summary.filled_trades)
    && nonnegativeInteger(summary.completed_trades)
    && nonnegativeInteger(summary.open_trades)
    && summary.completed_trades + summary.open_trades === summary.filled_trades
    && nonnegativeInteger(summary.wins)
    && nonnegativeInteger(summary.losses)
    && summary.wins + summary.losses === summary.completed_trades
    && probabilityOrNull(summary.win_rate)
    && finite(summary.realized_pnl_micros)
    && finiteOrNull(summary.expectancy_micros)
    && finite(summary.maximum_drawdown_micros)
    && summary.maximum_drawdown_micros >= 0
    && finite(summary.total_fees_micros)
    && summary.total_fees_micros >= 0
}

function researchTrade(value: unknown): value is ResearchTradeView {
  if (!record(value)) return false
  const trade = value as unknown as ResearchTradeView
  return nonEmpty(trade.trade_id)
    && /^\d{4}-\d{2}-\d{2}$/.test(trade.trading_date)
    && nonEmpty(trade.symbol)
    && nonEmpty(trade.structure)
    && researchTradeStatuses.has(trade.status)
    && researchTradeResults.has(trade.result)
    && Number.isInteger(trade.quantity)
    && trade.quantity !== 0
    && validTimestamp(trade.opened_at)
    && (trade.closed_at === null || validTimestamp(trade.closed_at))
    && (trade.duration_seconds === null || nonnegativeInteger(trade.duration_seconds))
    && finite(trade.entry_cash_flow_micros)
    && finiteOrNull(trade.exit_cash_flow_micros)
    && finiteOrNull(trade.pnl_micros)
    && finite(trade.maximum_loss_micros)
    && trade.maximum_loss_micros >= 0
    && finiteOrNull(trade.return_on_defined_risk)
    && (trade.exit_trigger === null || nonEmpty(trade.exit_trigger))
    && (trade.fees_micros === null || (finite(trade.fees_micros) && trade.fees_micros >= 0))
    && nonEmpty(trade.prediction_id)
    && nonEmpty(trade.candidate_id)
    && nonEmpty(trade.policy_version)
    && Array.isArray(trade.legs)
    && trade.legs.length === structureLegCount(trade.structure)
    && trade.legs.every((leg) => record(leg)
      && nonEmpty(leg.contract_id)
      && (leg.action === 'BUY' || leg.action === 'SELL')
      && optionSides.has(String(leg.side))
      && finite(leg.strike_micros)
      && leg.strike_micros > 0
      && Number.isInteger(leg.quantity)
      && Number(leg.quantity) > 0)
    && ((trade.status === 'CLOSED' && trade.closed_at !== null && trade.pnl_micros !== null)
      || trade.status !== 'CLOSED')
}

function researchMetric(value: unknown): value is ResearchMetricView {
  if (!record(value)) return false
  const metric = value as unknown as ResearchMetricView
  return nonEmpty(metric.population)
    && nonnegativeInteger(metric.observations)
    && nonnegativeInteger(metric.completed_trades)
    && metric.completed_trades <= metric.observations
    && nonnegativeInteger(metric.wins)
    && nonnegativeInteger(metric.losses)
    && metric.wins + metric.losses <= metric.completed_trades
    && probabilityOrNull(metric.win_rate)
    && finiteOrNull(metric.average_win_micros)
    && finiteOrNull(metric.average_loss_micros)
    && finiteOrNull(metric.expectancy_micros)
    && optionalFiniteOrNull(metric.expectancy_standard_error_micros)
    && optionalFiniteOrNull(metric.expectancy_ci95_lower_micros)
    && optionalFiniteOrNull(metric.expectancy_ci95_upper_micros)
    && optionalFiniteOrNull(metric.pnl_p05_micros)
    && optionalFiniteOrNull(metric.pnl_p25_micros)
    && optionalFiniteOrNull(metric.pnl_median_micros)
    && optionalFiniteOrNull(metric.pnl_p75_micros)
    && optionalFiniteOrNull(metric.pnl_p95_micros)
    && optionalFiniteOrNull(metric.expected_shortfall_5_micros)
    && finite(metric.total_pnl_micros)
    && (metric.total_defined_risk_micros === undefined
      || (finite(metric.total_defined_risk_micros) && metric.total_defined_risk_micros >= 0))
    && optionalFiniteOrNull(metric.return_on_defined_risk)
    && finite(metric.maximum_drawdown_micros)
    && metric.maximum_drawdown_micros >= 0
    && finite(metric.total_slippage_micros)
    && metric.total_slippage_micros >= 0
    && finite(metric.total_fees_micros)
    && metric.total_fees_micros >= 0
}

function optionalFiniteOrNull(value: unknown): boolean {
  return value === undefined || finiteOrNull(value)
}

function position(value: unknown): value is PositionView {
  if (!record(value)) return false
  const item = value as unknown as PositionView
  const hasProbabilityEvidence = item.probabilityTargetBeforeStop != null
    || item.probabilityStopBeforeTarget != null
  return nonEmpty(item.positionId)
    && positionSources.has(item.source)
    && nonEmpty(item.symbol)
    && nonEmpty(item.structure)
    && finite(item.quantity)
    && item.quantity !== 0
    && validTimestamp(item.openedAt)
    && finite(item.entryValue)
    && finiteOrNull(item.markValue)
    && finiteOrNull(item.unrealizedPnl)
    && nonnegativeOrNull(item.maxLoss)
    && finiteOrNull(item.targetValue)
    && finiteOrNull(item.stopValue)
    && timestampOrNull(item.exitDeadline)
    && (item.hardExitDeadline === undefined || timestampOrNull(item.hardExitDeadline))
    && nonnegativeOrNull(item.freshnessMs)
    && nonEmpty(item.status)
    && managerActions.has(item.managerAction)
    && nonEmptyOrNull(item.exitTrigger)
    && nonEmpty(item.executionInstruction)
    && finiteOrNull(item.returnOnRisk)
    && nonEmpty(item.policyVersion)
    && timestampOrNull(item.decisionAt)
    && Array.isArray(item.reasonCodes)
    && item.reasonCodes.every(nonEmpty)
    && nonEmpty(item.predictionId)
    && nonEmpty(item.candidateId)
    && (item.legs === undefined
      || (Array.isArray(item.legs)
        && item.legs.length === structureLegCount(item.structure)
        && item.legs.every(positionLeg)))
    && (item.markHistory === undefined
      || (Array.isArray(item.markHistory)
        && item.markHistory.length <= 240
        && item.markHistory.every(positionMark)
        && orderedTimestamps(item.markHistory.map((mark) => mark.at))))
    && optionalProbabilityOrNull(item.probabilityTargetBeforeStop)
    && optionalProbabilityOrNull(item.probabilityStopBeforeTarget)
    && (item.probabilityAuthorityLevel === undefined
      || item.probabilityAuthorityLevel === null
      || evidenceAuthorityLevels.has(item.probabilityAuthorityLevel))
    && (!hasProbabilityEvidence
      || (item.probabilityAuthorityLevel !== undefined
        && item.probabilityAuthorityLevel !== null))
    && optionalTimestampOrNull(item.probabilityUpdatedAt)
    && (!hasProbabilityEvidence
      || (item.probabilityUpdatedAt !== undefined && item.probabilityUpdatedAt !== null))
    && (item.lossProtection === undefined
      || item.lossProtection === null
      || lossProtection(item.lossProtection))
}

function lossProtection(value: unknown): boolean {
  if (!record(value)) return false
  const states = new Set(['Primed', 'LossWatch', 'Eligible', 'ReversalRequested', 'Reversed', 'Recovered', 'Flattened', 'Exhausted'])
  return nonEmpty(value.policyVersion)
    && nonEmpty(value.reversalChainId)
    && nonnegativeInteger(value.generation)
    && nonnegativeInteger(value.maximumReversals)
    && nonnegativeInteger(value.reversalsUsed)
    && value.maximumReversals === 1
    && value.reversalsUsed <= value.maximumReversals
    && typeof value.state === 'string'
    && states.has(value.state)
    && (value.oppositeDirection === 'UP' || value.oppositeDirection === 'DOWN')
    && nonEmpty(value.primedCandidateId)
    && validTimestamp(value.primedAt)
    && finite(value.watchReturnOnRisk)
    && finite(value.triggerReturnOnRisk)
    && finiteOrNull(value.latestAdverseExcursionReturnOnRisk)
    && finite(value.recoveryTargetPnl)
}

function positionMark(value: unknown): value is PositionMarkView {
  if (!record(value)) return false
  const mark = value as unknown as PositionMarkView
  return validTimestamp(mark.at)
    && finiteOrNull(mark.markValue)
    && finiteOrNull(mark.unrealizedPnl)
    && finiteOrNull(mark.returnOnRisk)
    && finiteOrNull(mark.underlyingPrice)
}

function positionLeg(value: unknown): value is SpreadLegView {
  if (!record(value)) return false
  const leg = value as unknown as SpreadLegView
  return nonEmpty(leg.contractId)
    && (leg.action === 'BUY' || leg.action === 'SELL')
    && optionSides.has(leg.side)
    && finite(leg.strike)
    && leg.strike > 0
    && Number.isInteger(leg.quantity)
    && leg.quantity > 0
    && optionalFiniteOrNull(leg.liquidationValue)
}

function orderedTimestamps(values: string[]): boolean {
  return values.every((value, index) => index === 0 || Date.parse(values[index - 1]) <= Date.parse(value))
}

function optionalProbabilityOrNull(value: unknown): boolean {
  return value === undefined || probabilityOrNull(value)
}

function optionalTimestampOrNull(value: unknown): boolean {
  return value === undefined || timestampOrNull(value)
}

function validLatency(latency: unknown, source: unknown, measuredAt: unknown): boolean {
  const absent = latency === null && source === null && measuredAt === null
  const measured = finite(latency)
    && latency >= 0
    && latency <= 60_000
    && source === 'BROKER_ROUND_TRIP'
    && validTimestamp(measuredAt)
  return absent || measured
}

function pricePoint(value: unknown): value is PricePoint {
  return record(value) && finite(value.minute) && finite(value.price)
}

function forecastPoint(value: unknown): value is ForecastPoint {
  if (!pricePoint(value)) return false
  const point = value as unknown as ForecastPoint
  return finite(point.p10)
    && finite(point.p25)
    && finite(point.p50)
    && finite(point.p75)
    && finite(point.p90)
    && point.p10 <= point.p25
    && point.p25 <= point.p50
    && point.p50 <= point.p75
    && point.p75 <= point.p90
}

function mover(value: unknown): value is MoverView {
  if (!record(value)) return false
  const item = value as unknown as MoverView
  return nonEmpty(item.symbol)
    && (item.direction === undefined || item.direction === 'UP' || item.direction === 'DOWN' || item.direction === 'FLAT')
    && Number.isInteger(item.rank) && item.rank > 0
    && Number.isInteger(item.previousRank) && item.previousRank > 0
    && finite(item.price)
    && finite(item.changePercent)
    && probabilityOrNull(item.modelUpProbability)
    && finite(item.freshnessMs) && item.freshnessMs >= 0
    && Array.isArray(item.sparkline) && item.sparkline.every(finite)
    && (item.status === undefined || nonEmpty(item.status))
    && (item.windowSeconds === undefined || (finite(item.windowSeconds) && item.windowSeconds > 0))
}

function contract(value: unknown): value is ContractView {
  if (!record(value)) return false
  const item = value as unknown as ContractView
  return nonEmpty(item.candidateId)
    && nonEmpty(item.scenarioSetId)
    && evidenceAuthorityLevels.has(item.authorityLevel)
    && nonEmpty(item.contractId)
    && nonEmpty(item.comparisonPairId)
    && optionSides.has(item.side)
    && finite(item.strike)
    && validTimestamp(`${item.expiration}T00:00:00Z`)
    && finite(item.bid) && item.bid >= 0
    && finite(item.ask) && item.ask >= item.bid
    && finite(item.breakeven)
    && probabilityOrNull(item.pTargetBeforeStopAfterCost)
    && finite(item.expectedPnl)
    && finite(item.expectedReturn)
    && (item.maxLoss === undefined || (finite(item.maxLoss) && item.maxLoss > 0))
    && finite(item.delta)
    && finite(item.gamma)
    && finite(item.theta)
    && finite(item.vega)
    && finite(item.impliedVolatility) && item.impliedVolatility >= 0
    && finite(item.quoteAgeSeconds) && item.quoteAgeSeconds >= 0
    && finite(item.greeksAgeSeconds) && item.greeksAgeSeconds >= 0
    && finite(item.liquidityScore)
    && finite(item.candidateScore)
    && nonEmpty(item.pricingModelVersion)
    && nonEmpty(item.costPolicyVersion)
    && nonEmpty(item.scenarioPolicyVersion)
    && Array.isArray(item.pnlForecast)
    && item.pnlForecast.length >= 2
    && item.pnlForecast.every(pnlForecastPoint)
    && item.pnlForecast[0].minute === 0
    && startsAtZero(item.pnlForecast[0])
}

function strategyOpportunity(value: unknown): value is StrategyOpportunityView {
  if (!record(value)) return false
  const item = value as unknown as StrategyOpportunityView
  const isSingle = item.kind === 'LONG_CALL' || item.kind === 'LONG_PUT'
  const legsValid = Array.isArray(item.legs)
    && item.legs.length === (isSingle ? 1 : structureLegCount(item.kind))
    && item.legs.every((leg) => record(leg)
      && nonEmpty(leg.contractId)
      && (leg.action === 'BUY' || leg.action === 'SELL')
      && optionSides.has(leg.side)
      && finite(leg.strike) && leg.strike > 0
      && Number.isInteger(leg.quantity) && leg.quantity > 0)
  return nonEmpty(item.opportunityId)
    && nonEmpty(item.strategyKey)
    && nonEmpty(item.candidateId)
    && (item.forecastAcceptanceId === undefined || nonEmpty(item.forecastAcceptanceId))
    && nonEmpty(item.scenarioSetId)
    && evidenceAuthorityLevels.has(item.authorityLevel)
    && strategyKinds.has(item.kind)
    && /^\d{4}-\d{2}-\d{2}$/.test(item.expiration)
    && legsValid
    && probabilityOrNull(item.probabilityTarget)
    && probabilityOrNull(item.probabilityStop)
    && finite(item.expectedPnl)
    && finite(item.expectedReturnOnRisk)
    && finiteOrNull(item.expectedShortfall05)
    && finite(item.maxLoss) && item.maxLoss > 0
    && finiteOrNull(item.maxProfit)
    && finite(item.liquidityScore) && item.liquidityScore >= 0 && item.liquidityScore <= 100
    && finite(item.fillUncertainty) && item.fillUncertainty >= 0
    && Array.isArray(item.rankingLabels)
    && item.rankingLabels.every((label) => strategyRankingLabels.has(label))
    && unique(item.rankingLabels)
    && finite(item.rankingScore)
    && nonEmpty(item.rankingPolicyVersion)
    && (item.forecastFit === undefined || item.forecastFit === 'MATCH' || item.forecastFit === 'ALTERNATE' || item.forecastFit === 'MISMATCH')
    && (item.coneRelation === undefined || item.coneRelation === 'INSIDE_80' || item.coneRelation === 'ABOVE_P50' || item.coneRelation === 'BELOW_P50')
    && (item.forecastCompatibility === undefined || forecastCompatibilityEvidence(item.forecastCompatibility, item.candidateId))
    && (item.tradeQualification === undefined || tradeQualification(item.tradeQualification, item))
    && (item.shadowHierarchicalScore === undefined || shadowHierarchicalScore(item.shadowHierarchicalScore))
    && (item.simLearning === undefined || simLearningOpportunity(item.simLearning))
    && (!isSingle || (item.legs[0].action === 'BUY'
      && item.legs[0].side === (item.kind === 'LONG_CALL' ? 'CALL' : 'PUT')))
}

function simLearningOpportunity(value: unknown): boolean {
  if (!record(value)) return false
  return nonEmpty(value.policyVersion)
    && value.authority === 'SIM_ONLY_VETO_OR_REWEIGHT_NO_RISK_INCREASE'
    && typeof value.baselineEligible === 'boolean'
    && typeof value.enhancedLaneEligible === 'boolean'
    && new Set([
      'ALLOW',
      'ALLOW_REDUCED_CONFIDENCE',
      'REJECT_DIRECTION_UNCERTAIN',
      'REJECT_TARGET_UNREACHABLE',
      'REJECT_INVALIDATION_FIRST',
      'REJECT_VOLATILITY_SCENARIO',
      'REJECT_STRUCTURE_PROFILE',
      'REJECT_AFTER_COST_EDGE',
    ]).has(String(value.disposition))
    && Array.isArray(value.reasonCodes)
    && value.reasonCodes.every(nonEmpty)
    && (value.structureRecommendationId === null || nonEmpty(value.structureRecommendationId))
    && (value.structureEvidenceState === null || nonEmpty(value.structureEvidenceState))
}

function shadowHierarchicalScore(value: unknown): boolean {
  return record(value)
    && probability(value.forecastQuality)
    && probability(value.barrierCompatibility)
    && probability(value.structureEconomics)
    && probability(value.executionQuality)
    && probabilityOrNull(value.portfolioRisk)
    && probability(value.total)
    && value.authority === 'SHADOW_ONLY_NO_EXECUTION_AUTHORITY'
    && nonEmpty(value.policyVersion)
}

function tradeQualification(value: unknown, opportunity: StrategyOpportunityView): boolean {
  if (!record(value)) return false
  const checks = value.checks
  const greek = value.greekExposure
  return nonEmpty(value.qualificationId)
    && value.opportunityId === opportunity.opportunityId
    && value.candidateId === opportunity.candidateId
    && value.forecastAcceptanceId === opportunity.forecastAcceptanceId
    && value.scenarioSetId === opportunity.scenarioSetId
    && new Set(['SHADOW_PASS', 'SHADOW_REJECT', 'INDETERMINATE']).has(String(value.disposition))
    && value.authority === 'SHADOW_ONLY_UNVALIDATED'
    && finite(value.overallScore) && Number(value.overallScore) >= 0 && Number(value.overallScore) <= 1
    && finite(value.stressedExpectedPnl)
    && probability(value.directionProbability)
    && (greek === null || (record(greek)
      && finite(greek.netDelta)
      && finite(greek.netGamma)
      && finite(greek.netThetaPerDay)
      && finite(greek.netVegaPerIvPoint)
      && finite(greek.expectedDirectionalPnl)))
    && Array.isArray(checks)
    && checks.length > 0
    && checks.every((check) => record(check)
      && nonEmpty(check.key)
      && new Set(['PASS', 'WARN', 'FAIL', 'INDETERMINATE']).has(String(check.status))
      && finite(check.score) && Number(check.score) >= 0 && Number(check.score) <= 1
      && nonEmpty(check.summary))
    && Array.isArray(value.reasonCodes)
    && value.reasonCodes.every(nonEmpty)
    && nonEmpty(value.policyVersion)
}

function compatibilityBarrier(value: unknown): boolean {
  return record(value)
    && new Set(['ECONOMIC_BREAKEVEN', 'STRIKE', 'SHORT_STRIKE']).has(String(value.level))
    && new Set(['UPSIDE', 'DOWNSIDE']).has(String(value.side))
    && finite(value.price) && Number(value.price) > 0
    && finite(value.normalizedDistance) && Number(value.normalizedDistance) >= 0
    && nonnegativeInteger(value.horizonSeconds) && Number(value.horizonSeconds) > 0
    && probability(value.rawProbabilityTouch)
    && probability(value.probabilityTouch)
    && probability(value.probabilityTerminalCross)
    && Number(value.probabilityTouch) >= Number(value.probabilityTerminalCross)
    && nonnegativeOrNull(value.touchTimeP50Seconds)
    && probabilityOrNull(value.confidenceLower)
    && probabilityOrNull(value.confidenceUpper)
    && nonEmpty(value.authority)
    && nonEmpty(value.modelVersion)
    && (value.challengerProbabilityTouch === undefined || probability(value.challengerProbabilityTouch))
    && (value.challengerTouchTimeP50Seconds === undefined || nonnegativeOrNull(value.challengerTouchTimeP50Seconds))
    && (value.challengerAuthority === undefined || value.challengerAuthority === 'SHADOW_ONLY_UNCALIBRATED')
    && (value.challengerModelVersion === undefined || nonEmpty(value.challengerModelVersion))
}

function forecastCompatibilityEvidence(value: unknown, candidateId?: string): value is ForecastCompatibilityEvidenceView {
  if (!record(value)) return false
  return nonEmpty(value.compatibilityId)
    && nonEmpty(value.forecastId)
    && nonEmpty(value.snapshotId)
    && nonEmpty(value.candidateId)
    && (candidateId === undefined || value.candidateId === candidateId)
    && strategyKinds.has(String(value.structureKind))
    && new Set(['REACH_ECONOMIC_BREAKEVEN', 'DEFEND_ECONOMIC_BREAKEVEN']).has(String(value.objective))
    && new Set(['HIGH', 'MEDIUM', 'LOW', 'INDETERMINATE']).has(String(value.fit))
    && new Set(['PASS', 'SHADOW_REJECT', 'REJECT', 'INDETERMINATE']).has(String(value.disposition))
    && new Set(['SHADOW', 'SOFT', 'HARD']).has(String(value.gateMode))
    && typeof value.gateEligible === 'boolean'
    && (value.primaryBarrier === null || compatibilityBarrier(value.primaryBarrier))
    && (value.secondaryBarrier === null || compatibilityBarrier(value.secondaryBarrier))
    && Array.isArray(value.reasonCodes)
    && value.reasonCodes.length > 0
    && value.reasonCodes.every(nonEmpty)
    && nonEmpty(value.policyVersion)
}

function forecastCompatibilitySummary(value: unknown, predictionId: string | null): value is ForecastCompatibilitySummaryView {
  if (!record(value) || !Array.isArray(value.evidence)) return false
  const evidence = value.evidence as unknown[]
  const passes = evidence.filter((item) => record(item) && item.disposition === 'PASS').length
  const rejects = evidence.filter((item) => record(item) && new Set(['SHADOW_REJECT', 'REJECT']).has(String(item.disposition))).length
  const indeterminate = evidence.filter((item) => record(item) && item.disposition === 'INDETERMINATE').length
  return new Set(['SHADOW', 'SOFT', 'HARD']).has(String(value.gateMode))
    && nonEmpty(value.policyVersion)
    && nonEmpty(value.authority)
    && nonnegativeInteger(value.observations)
    && Number(value.observations) === evidence.length
    && Number(value.passes) === passes
    && Number(value.shadowRejections) === rejects
    && Number(value.indeterminate) === indeterminate
    && passes + rejects + indeterminate === evidence.length
    && typeof value.gateEligible === 'boolean'
    && evidence.every((item) => forecastCompatibilityEvidence(item))
    && (predictionId === null || evidence.every((item) => record(item) && item.forecastId === predictionId))
    && unique(evidence.filter(record).map((item) => String(item.candidateId)))
}

function spread(value: unknown): value is SpreadView {
  if (!record(value) || !record(value.pnlQuantiles) || !record(value.versions)) return false
  const item = value as unknown as SpreadView
  const quantiles = item.pnlQuantiles
  return nonEmpty(item.evaluationId)
    && nonEmpty(item.candidateId)
    && (item.forecastAcceptanceId === undefined || nonEmpty(item.forecastAcceptanceId))
    && nonEmpty(item.scenarioSetId)
    && evidenceAuthorityLevels.has(item.authorityLevel)
    && spreadKinds.has(item.kind)
    && validTimestamp(`${item.expiration}T00:00:00Z`)
    && priceEffects.has(item.priceEffect)
    && finite(item.netPrice) && item.netPrice > 0
    && finite(item.width) && item.width > 0
    && finite(item.breakeven)
    && finite(item.maxLoss) && item.maxLoss > 0
    && finite(item.maxProfit) && item.maxProfit > 0
    && spreadLeg(item.longLeg, 'BUY')
    && spreadLeg(item.shortLeg, 'SELL')
    && validSpreadLegs(item)
    && validSpreadLegRelationship(item)
    && probability(item.probabilityTarget)
    && probability(item.probabilityStop)
    && probability(item.probabilityInvalidation)
    && probability(item.probabilityTimeExit)
    && finite(item.expectedPnl)
    && finite(item.medianPnl)
    && finite(quantiles.p05) && finite(quantiles.p25) && finite(quantiles.p50)
    && finite(quantiles.p75) && finite(quantiles.p95)
    && quantiles.p05 <= quantiles.p25 && quantiles.p25 <= quantiles.p50
    && quantiles.p50 <= quantiles.p75 && quantiles.p75 <= quantiles.p95
    && finite(item.expectedShortfall05)
    && finite(item.expectedReturnOnRisk)
    && finite(item.liquidityScore) && item.liquidityScore >= 0 && item.liquidityScore <= 100
    && finite(item.fillUncertainty) && item.fillUncertainty >= 0
    && finiteOrNull(item.balancedScore)
    && Array.isArray(item.rankingLabels)
    && item.rankingLabels.every((label) => nonEmpty(label) && spreadRankingLabels.has(label))
    && unique(item.rankingLabels)
    && optionalPlaybook(item.playbook)
    && nonEmpty(item.versions.generator)
    && nonEmpty(item.versions.costPolicy)
    && nonEmpty(item.versions.scenarioSet)
    && nonEmpty(item.versions.exitPolicy)
    && nonEmpty(item.versions.rankingPolicy)
}

function optionalPlaybook(value: SpreadView['playbook'] | unknown): boolean {
  if (value === undefined) return true
  if (!record(value)) return false
  return nonEmpty(value.templateId)
    && nonEmpty(value.name)
    && (value.horizon === 'INTRADAY' || value.horizon === 'SWING')
    && typeof value.useWhen === 'string'
    && typeof value.entry === 'string'
    && typeof value.exit === 'string'
}

function spreadLeg(value: unknown, action: 'BUY' | 'SELL'): value is SpreadLegView {
  if (!record(value)) return false
  const leg = value as unknown as SpreadLegView
  return nonEmpty(leg.contractId)
    && leg.action === action
    && optionSides.has(leg.side)
    && finite(leg.strike) && leg.strike > 0
    && Number.isInteger(leg.quantity) && leg.quantity > 0
}

function validSpreadLegs(item: SpreadView): boolean {
  if (!item.legs || item.legs.length === 0) return true
  return item.legs.every((leg) => spreadLeg(leg, leg.action))
    && item.legs.some((leg) => leg.action === 'BUY')
    && item.legs.some((leg) => leg.action === 'SELL')
}

function validSpreadLegRelationship(item: SpreadView): boolean {
  switch (item.kind) {
    case 'BULL_CALL_DEBIT':
      return item.priceEffect === 'DEBIT' && item.longLeg.side === 'CALL' && item.shortLeg.side === 'CALL' && item.longLeg.strike < item.shortLeg.strike && item.width > item.netPrice
    case 'BEAR_CALL_CREDIT':
      return item.priceEffect === 'CREDIT' && item.longLeg.side === 'CALL' && item.shortLeg.side === 'CALL' && item.longLeg.strike > item.shortLeg.strike && item.width > item.netPrice
    case 'BEAR_PUT_DEBIT':
      return item.priceEffect === 'DEBIT' && item.longLeg.side === 'PUT' && item.shortLeg.side === 'PUT' && item.longLeg.strike > item.shortLeg.strike && item.width > item.netPrice
    case 'BULL_PUT_CREDIT':
      return item.priceEffect === 'CREDIT' && item.longLeg.side === 'PUT' && item.shortLeg.side === 'PUT' && item.longLeg.strike < item.shortLeg.strike && item.width > item.netPrice
    case 'CALL_CALENDAR_DEBIT':
      return item.priceEffect === 'DEBIT' && item.longLeg.side === 'CALL' && item.shortLeg.side === 'CALL' && item.longLeg.strike === item.shortLeg.strike
    case 'PUT_CALENDAR_DEBIT':
      return item.priceEffect === 'DEBIT' && item.longLeg.side === 'PUT' && item.shortLeg.side === 'PUT' && item.longLeg.strike === item.shortLeg.strike
    case 'IRON_CONDOR':
    case 'IRON_BUTTERFLY':
      return validIronPackage(item)
    case 'CALL_BUTTERFLY':
      return validButterfly(item, 'CALL')
    case 'PUT_BUTTERFLY':
      return validButterfly(item, 'PUT')
  }
}

function validIronPackage(item: SpreadView): boolean {
  const legs = item.legs && item.legs.length > 0 ? item.legs : [item.longLeg, item.shortLeg]
  if (item.priceEffect !== 'CREDIT' || legs.length !== 4) return false
  const longPuts = legs.filter((leg) => leg.action === 'BUY' && leg.side === 'PUT')
  const shortPuts = legs.filter((leg) => leg.action === 'SELL' && leg.side === 'PUT')
  const shortCalls = legs.filter((leg) => leg.action === 'SELL' && leg.side === 'CALL')
  const longCalls = legs.filter((leg) => leg.action === 'BUY' && leg.side === 'CALL')
  if (longPuts.length !== 1 || shortPuts.length !== 1 || shortCalls.length !== 1 || longCalls.length !== 1) return false
  return longPuts[0].strike < shortPuts[0].strike && shortPuts[0].strike <= shortCalls[0].strike && shortCalls[0].strike < longCalls[0].strike
}

function validButterfly(item: SpreadView, side: 'CALL' | 'PUT'): boolean {
  const legs = item.legs && item.legs.length > 0 ? item.legs : [item.longLeg, item.shortLeg]
  if (item.priceEffect !== 'DEBIT' || legs.length !== 3) return false
  const longs = legs.filter((leg) => leg.action === 'BUY' && leg.side === side)
  const shorts = legs.filter((leg) => leg.action === 'SELL' && leg.side === side)
  return longs.length === 2 && shorts.length === 1 && shorts[0].quantity === 2
}

function pnlForecastPoint(value: unknown): value is PnlForecastPoint {
  if (!record(value)) return false
  const point = value as unknown as PnlForecastPoint
  return finite(point.minute)
    && point.minute >= 0
    && finite(point.p10)
    && finite(point.p25)
    && finite(point.p50)
    && finite(point.p75)
    && finite(point.p90)
    && point.p10 <= point.p25
    && point.p25 <= point.p50
    && point.p50 <= point.p75
    && point.p75 <= point.p90
}

function validComparisonPairs(contracts: ContractView[]): boolean {
  const pairs = new Map<string, { calls: ContractView[]; puts: ContractView[] }>()
  for (const contract of contracts) {
    const pair = pairs.get(contract.comparisonPairId) ?? { calls: [], puts: [] }
    if (contract.side === 'CALL') pair.calls.push(contract)
    if (contract.side === 'PUT') pair.puts.push(contract)
    pairs.set(contract.comparisonPairId, pair)
  }
  return [...pairs.values()].every((pair) => pair.calls.length === 1
    && pair.puts.length === 1
    && sameMinuteGrid(pair.calls[0].pnlForecast, pair.puts[0].pnlForecast))
}

function validPnlHorizon(contract: ContractView, horizonMinutes: number | null): boolean {
  if (horizonMinutes === null || contract.pnlForecast.at(-1)?.minute !== horizonMinutes) return false
  return contract.pnlForecast.every((point, index) => index === 0 || point.minute > contract.pnlForecast[index - 1].minute)
}

function startsAtZero(point: PnlForecastPoint): boolean {
  return point.p10 === 0 && point.p25 === 0 && point.p50 === 0 && point.p75 === 0 && point.p90 === 0
}

function sameMinuteGrid(left: PnlForecastPoint[], right: PnlForecastPoint[]): boolean {
  return left.length === right.length && left.every((point, index) => point.minute === right[index].minute)
}

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}

function finite(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value)
}

function finiteOrNull(value: unknown): value is number | null {
  return value === null || finite(value)
}

function nonnegativeInteger(value: unknown): value is number {
  return Number.isInteger(value) && finite(value) && value >= 0
}

function nonnegativeOrNull(value: unknown): value is number | null {
  return value === null || (finite(value) && value >= 0)
}

function probability(value: unknown): value is number {
  return finite(value) && value >= -1e-12 && value <= 1 + 1e-9
}

function probabilityOrNull(value: unknown): value is number | null {
  return value === null || probability(value)
}

function nonEmpty(value: unknown): value is string {
  return typeof value === 'string' && value.trim().length > 0
}

function nonEmptyOrNull(value: unknown): value is string | null {
  return value === null || nonEmpty(value)
}

function validTimestamp(value: unknown): value is string {
  return nonEmpty(value) && !Number.isNaN(Date.parse(value))
}

function timestampOrNull(value: unknown): value is string | null {
  return value === null || validTimestamp(value)
}

function fingerprintOrNull(value: unknown): value is string | null {
  return value === null || (typeof value === 'string' && /^[a-fA-F0-9]{64}$/.test(value))
}

function unique(values: string[]): boolean {
  return new Set(values).size === values.length
}
