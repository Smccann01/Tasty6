import type { ContractView, ControlPlaneView, OptionSide, PredictiveTradeView, SpreadView } from '../../src/domain/view'

export function controlPlaneTestView(): ControlPlaneView {
  return {
    schemaVersion: 1,
    runId: 'test-run',
    generatedAt: '2026-09-21T16:00:00Z',
    engine: {
      state: 'ACTIVE',
      sourceLagMs: 40,
      recovery: false,
      performanceMode: 'NORMAL',
      newEntriesPaused: false,
      operatorPaused: false,
      controlPaused: false,
      brokerWriteCapability: 'NONE',
    },
    flightControl: {
      schemaVersion: 1,
      policyVersion: 'TASTY6_FLY_BY_WIRE_V1',
      authority: 'BOUNDED_SIM',
      operatorIntent: 'BALANCED',
      observedAt: '2026-09-21T16:00:00Z',
      safetyMode: 'NOMINAL',
      missionMode: 'TREND_ATTACK',
      commandedSafetyMode: 'NOMINAL',
      commandedMissionMode: 'TREND_ATTACK',
      activeProfile: {
        profileId: 'TREND_LOW_IV_DEBIT_V1',
        profileHash: '1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef',
        safetyMode: 'NOMINAL',
        missionMode: 'TREND_ATTACK',
        setpoints: {
          allowedStrategyFamilies: ['DIRECTIONAL_DEBIT', 'CALENDAR'],
          sizeMultiplier: 0.75,
          minimumExpectedPnl: 2,
          minimumReturnOnRisk: 0.02,
          minimumFillProbability: 0.60,
          entryStyle: 'BOUNDED_MARKETABLE_LIMIT',
          orderTtlSeconds: 8,
          maximumReprices: 1,
          attention: { watchCapacity: 20, hotCapacity: 5, attackCapacity: 3, watchMinimumScore: 18, hotMinimumScore: 22, attackMinimumScore: 40 },
          managementPolicy: 'FAST_TREND_MANAGEMENT_V1',
          hedgeMode: 'SHADOW',
        },
      },
      commandedProfile: {
        profileId: 'TREND_LOW_IV_DEBIT_V1',
        profileHash: '1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef',
        safetyMode: 'NOMINAL',
        missionMode: 'TREND_ATTACK',
        setpoints: {
          allowedStrategyFamilies: ['DIRECTIONAL_DEBIT', 'CALENDAR'],
          sizeMultiplier: 0.75,
          minimumExpectedPnl: 2,
          minimumReturnOnRisk: 0.02,
          minimumFillProbability: 0.60,
          entryStyle: 'BOUNDED_MARKETABLE_LIMIT',
          orderTtlSeconds: 8,
          maximumReprices: 1,
          attention: { watchCapacity: 20, hotCapacity: 5, attackCapacity: 3, watchMinimumScore: 18, hotMinimumScore: 22, attackMinimumScore: 40 },
          managementPolicy: 'FAST_TREND_MANAGEMENT_V1',
          hedgeMode: 'SHADOW',
        },
      },
      applied: true,
      transitionPending: false,
      confirmationFrames: 0,
      reasonCodes: ['DIRECTIONAL_REGIME'],
      nextCondition: 'EXECUTE_BEST_QUALIFIED_CANDIDATE',
      interlocks: [],
      recentTransitions: [],
      brokerWriteCapability: 'NONE',
    },
    policy: {
      bundleVersion: 'TASTY6_OPERATING_POLICY_BUNDLE_V2_DIRECTIONAL_BREAKOUT',
      bundleHash: 'abc123def4567890abcd',
      forecastAcceptanceVersion: 'TASTYCAST_FORECAST_ACCEPTANCE_V1',
      optionAuthorityVersion: 'TASTY6_OPTION_AUTHORITY_STRICT_V1',
      compatibilityVersion: 'TASTYCAST_FORECAST_COMPATIBILITY_SHADOW_V1',
      qualificationVersion: 'TASTY6_TRADE_QUALIFICATION_DIRECTIONAL_EV_V2',
      simExecutionVersion: 'TASTY6_SIM_DIRECTIONAL_BREAKOUT_POLICY_V2',
      fillVersion: 'conservative_natural_side_live_sim_v1',
      positionVersion: 'TASTY6_POSITION_POLICY_ENTRY_REFERENCED_STOP_V2',
      forecastTradeVersion: 'TASTY6_FORECAST_TRADE_POLICY_V2_DIRECTIONAL_BREAKOUT',
      simExecution: {
        minimumReturnOnRisk: 0.05,
        minimumLiquidityScore: 40,
        maximumFillUncertaintyBps: 1500,
        maximumCandidateLoss: 500,
        maximumTotalDefinedRisk: 2000,
        maximumOpenPositions: 5,
        maximumDailySelectedOrders: 10_000,
        maximumDailyLoss: 10_000,
        symbolCooldownSeconds: 900,
        minimumEntryStopHeadroomReturnOnRisk: 0.05,
        effectiveMinimumEntryLiquidationReturnOnRisk: -0.15,
      },
      forecastTrade: {
        version: 'TASTY6_FORECAST_TRADE_POLICY_V2_DIRECTIONAL_BREAKOUT',
        profitTargetReturnOnRisk: 0.30,
        stopLossReturnOnRisk: -0.20,
        holdFloorSeconds: 180,
        holdCeilingSeconds: 900,
        invalidationMarks: 2,
        invalidationGraceSeconds: 90,
        ranking: { expectedValue: 0.45, directionalEdge: 0.20, returnOnRisk: 0.25, liquidity: 0.10 },
      },
      compiledForecastTrade: {
        version: 'TASTY6_FORECAST_TRADE_POLICY_V2_DIRECTIONAL_BREAKOUT',
        profitTargetReturnOnRisk: 0.30,
        stopLossReturnOnRisk: -0.20,
        holdFloorSeconds: 180,
        holdCeilingSeconds: 900,
        invalidationMarks: 2,
        invalidationGraceSeconds: 90,
        ranking: { expectedValue: 0.45, directionalEdge: 0.20, returnOnRisk: 0.25, liquidity: 0.10 },
      },
      compiledSimExecution: {
        minimumReturnOnRisk: 0.05,
        minimumLiquidityScore: 40,
        maximumFillUncertaintyBps: 1500,
        maximumCandidateLoss: 500,
        maximumTotalDefinedRisk: 2000,
        maximumOpenPositions: 5,
        maximumDailySelectedOrders: 10_000,
        maximumDailyLoss: 10_000,
        symbolCooldownSeconds: 900,
        minimumEntryStopHeadroomReturnOnRisk: 0.05,
        effectiveMinimumEntryLiquidationReturnOnRisk: -0.15,
      },
      overlay: { present: false, authority: 'SESSION_SCOPED_SIM_OVERLAY_NOT_ATTACHED' },
    },
    funnel: {
      forecastAccepted: 2,
      forecastRejected: 1,
      optionEvaluations: 10,
      selected: 1,
      filled: 1,
      open: 1,
      closed: 0,
      rejectionReasons: { FORECAST_NOT_ACCEPTED: 1 },
    },
    counterfactuals: [
      { policy: 'EDGE10_ROR2', minimumDirectionalEdge: 0.10, minimumReturnOnRisk: 0.02, eligibleNow: 3 },
    ],
    managementShadow: [],
    pendingOrders: [],
    operator: {
      authority: 'AUDITED_SIM_OPERATIONS',
      endpoint: '/operator-api/commands',
      supportedCommands: ['PAUSE_NEW_ENTRIES', 'RESUME_NEW_ENTRIES', 'CANCEL_PENDING_ORDER', 'FORCE_CLOSE_POSITION', 'SET_SIM_OVERLAY', 'CLEAR_SIM_OVERLAY', 'SET_CONTROL_INTENT', 'SET_CONTROL_AUTHORITY', 'RECORD_LESSON', 'RETRACT_LESSON', 'SUBMIT_SIM_CANDIDATE'],
    },
  }
}

function contract(side: OptionSide, strike: number, rank: number, comparisonPairId: string): ContractView {
  const expectedReturn = side === 'CALL' ? 0.2 - rank * 0.02 : -0.04 - rank * 0.01
  return {
    candidateId: `test-candidate-${side}-${strike}`,
    scenarioSetId: 'test-scenario-set-id',
    authorityLevel: 'SCENARIO_EVALUATED',
    contractId: `TEST-20261016-${side}-${strike}`,
    comparisonPairId,
    side,
    strike,
    expiration: '2026-10-16',
    bid: 1.1,
    ask: 1.2,
    breakeven: side === 'CALL' ? strike + 1.2 : strike - 1.2,
    pTargetBeforeStopAfterCost: 0.4,
    expectedPnl: expectedReturn * 100,
    expectedReturn,
    delta: side === 'CALL' ? 0.5 : -0.5,
    gamma: 0.03,
    theta: -0.08,
    vega: 0.15,
    impliedVolatility: 0.3,
    quoteAgeSeconds: 2,
    greeksAgeSeconds: 3,
    liquidityScore: 90,
    candidateScore: 80 - rank,
    pricingModelVersion: 'test-pricer-v1',
    costPolicyVersion: 'test-cost-v1',
    scenarioPolicyVersion: 'test-scenario-v1',
    pnlForecast: [
      { minute: 0, p10: 0, p25: 0, p50: 0, p75: 0, p90: 0 },
      side === 'CALL'
        ? { minute: 15, p10: -0.4, p25: -0.15, p50: expectedReturn, p75: 0.55, p90: 0.9 }
        : { minute: 15, p10: -0.45, p25: -0.25, p50: expectedReturn, p75: 0.2, p90: 0.55 },
    ],
  }
}

export const authoritativeTestView: PredictiveTradeView = {
  provenance: {
    dataState: 'REPLAY',
    label: 'Recorded test projection',
    generatedAt: '2026-09-16T00:47:59Z',
  },
  liveControl: {
    brokerWriteCapability: 'NONE',
    gatewayState: 'UNAVAILABLE',
    armRequired: true,
    armTtlSeconds: 120,
    armEndpoint: null,
    gateDecisionId: null,
    orderFingerprint: null,
  },
  operatingContext: {
    marketHours: 'NORMAL',
    executionMode: 'SIM',
    brokerEnvironment: 'PROD',
    connectionState: 'REPLAY',
    latencyMs: null,
    latencySource: null,
    measuredAt: null,
  },
  availability: {
    marketData: 'AVAILABLE',
    movers: 'AVAILABLE',
    prediction: 'AVAILABLE',
    options: 'AVAILABLE',
    spreads: 'AWAITING_BUILD_6',
    positions: 'AWAITING_BUILD_8',
  },
  symbol: 'SPY',
  snapshotId: 'test-snapshot',
  predictionId: 'test-prediction',
  decisionTimestamp: '2026-09-16T00:47:59Z',
  horizonMinutes: 15,
  underlyingPrice: 185,
  modelUpProbability: 0.6,
  confidence: 0.65,
  calibrationVersion: 'test-calibration',
  modelVersion: 'test-model',
  freshnessMs: 25,
  marketState: 'Closed',
  actual: [
    { minute: -5, price: 184.5 },
    { minute: 0, price: 185 },
  ],
  forecast: [
    { minute: 0, price: 185, p10: 185, p25: 185, p50: 185, p75: 185, p90: 185 },
    { minute: 15, price: 186, p10: 182, p25: 184, p50: 186, p75: 188, p90: 190 },
  ],
  movers: [],
  contracts: [
    contract('CALL', 185, 1, 'test-pair-atm'),
    contract('CALL', 190, 2, 'test-pair-otm'),
    contract('PUT', 185, 3, 'test-pair-atm'),
    contract('PUT', 180, 4, 'test-pair-otm'),
  ],
  spreads: [],
  positions: [],
  forecastAcceptance: {
    acceptanceId: 'forecast-acceptance/test-prediction/900/test-policy-v1',
    forecastId: 'test-prediction',
    horizonSeconds: 900,
    policyVersion: 'test-policy-v1',
    disposition: 'ACCEPTED_UNCALIBRATED',
    archetype: 'MODERATE_BULLISH',
    overallScore: 0.755,
    minimumScore: 0.6,
    components: {
      directionEdge: 0.8,
      calibration: 0.5,
      modelConsensus: 0.8,
      regimeConfidence: 0.8,
      dataQuality: 1,
    },
    reasonCodes: ['ACCEPTED_FOR_SIM_RESEARCH_UNCALIBRATED'],
  },
}

export function marketOnlyTestView(): PredictiveTradeView {
  const view = structuredClone(authoritativeTestView)
  view.availability.prediction = 'AWAITING_BUILD_4'
  view.availability.options = 'AWAITING_BUILD_6'
  view.predictionId = null
  view.horizonMinutes = null
  view.modelUpProbability = null
  view.confidence = null
  view.calibrationVersion = null
  view.modelVersion = null
  view.forecast = []
  view.contracts = []
  view.spreads = []
  view.forecastAcceptance = undefined
  return view
}

function spread(candidateId: string, longStrike: number, shortStrike: number, labels: string[], ev: number): SpreadView {
  return {
    evaluationId: `test-evaluation-${candidateId}`,
    candidateId,
    forecastAcceptanceId: authoritativeTestView.forecastAcceptance?.acceptanceId,
    scenarioSetId: 'test-scenario-set-id',
    authorityLevel: 'CALIBRATED',
    kind: 'BULL_CALL_DEBIT',
    expiration: '2026-10-16',
    priceEffect: 'DEBIT',
    netPrice: 2.48,
    width: shortStrike - longStrike,
    breakeven: longStrike + 2.48,
    maxLoss: 250,
    maxProfit: 250,
    longLeg: { contractId: `TEST-C-${longStrike}`, action: 'BUY', side: 'CALL', strike: longStrike, quantity: 1 },
    shortLeg: { contractId: `TEST-C-${shortStrike}`, action: 'SELL', side: 'CALL', strike: shortStrike, quantity: 1 },
    legs: [
      { contractId: `TEST-C-${longStrike}`, action: 'BUY', side: 'CALL', strike: longStrike, quantity: 1 },
      { contractId: `TEST-C-${shortStrike}`, action: 'SELL', side: 'CALL', strike: shortStrike, quantity: 1 },
    ],
    probabilityTarget: 0.497,
    probabilityStop: 0.191,
    probabilityInvalidation: 0.052,
    probabilityTimeExit: 0.26,
    expectedPnl: ev,
    medianPnl: 31,
    pnlQuantiles: { p05: -126, p25: -14, p50: 31, p75: 92, p95: 182 },
    expectedShortfall05: -148,
    expectedReturnOnRisk: ev / 250,
    liquidityScore: 88,
    fillUncertainty: 9,
    balancedScore: 0.81,
    rankingLabels: labels,
    versions: {
      generator: 'spread-gen-test-v1',
      costPolicy: 'cost-test-v1',
      scenarioSet: 'scenario-test-v1',
      exitPolicy: 'exit-test-v1',
      rankingPolicy: 'ranking-test-v1',
    },
  }
}

export function authoritativeSpreadTestView(): PredictiveTradeView {
  const view = structuredClone(authoritativeTestView)
  view.availability.spreads = 'AVAILABLE'
  view.spreads = [
    spread('spread-balanced', 185, 190, ['BEST_BALANCED', 'PARETO_FRONTIER'], 47.3),
    spread('spread-directional', 182.5, 187.5, ['BEST_DIRECTIONAL_EDGE', 'PARETO_FRONTIER'], 29),
  ]
  return view
}

export function authoritativeConnectedSimTestView(): PredictiveTradeView {
  const view = structuredClone(authoritativeTestView)
  view.provenance.dataState = 'LIVE_HEALTHY'
  view.provenance.label = 'Connected production market data · simulation execution'
  view.operatingContext = {
    marketHours: 'NORMAL',
    executionMode: 'SIM',
    brokerEnvironment: 'PROD',
    connectionState: 'CONNECTED',
    latencyMs: 12.4,
    latencySource: 'BROKER_ROUND_TRIP',
    measuredAt: '2026-09-16T04:00:00Z',
  }
  return view
}

export function authoritativePositionTestView(): PredictiveTradeView {
  const view = structuredClone(authoritativeTestView)
  view.availability.positions = 'AVAILABLE'
  view.positions = [{
    positionId: 'sim-position-1',
    source: 'SIM',
    symbol: 'SPY',
    structure: '185/190 CALL DEBIT SPREAD',
    quantity: 1,
    openedAt: '2026-09-16T00:35:00Z',
    entryValue: 248,
    markValue: 279,
    unrealizedPnl: 31,
    maxLoss: 248,
    targetValue: 74.4,
    stopValue: -49.6,
    exitDeadline: '2026-09-16T01:00:00Z',
    freshnessMs: 18,
    status: 'OPEN',
    managerAction: 'HOLD',
    exitTrigger: null,
    executionInstruction: 'NONE',
    returnOnRisk: 0.125,
    policyVersion: 'exit-test-v1',
    decisionAt: '2026-09-16T00:47:59Z',
    reasonCodes: ['EXIT_THRESHOLDS_NOT_REACHED'],
    predictionId: 'test-prediction',
    candidateId: 'spread-balanced',
    legs: [
      { contractId: 'TEST-C-185', action: 'BUY', side: 'CALL', strike: 185, quantity: 1 },
      { contractId: 'TEST-C-190', action: 'SELL', side: 'CALL', strike: 190, quantity: 1 },
    ],
    markHistory: [
      { at: '2026-09-16T00:35:00Z', markValue: 248, unrealizedPnl: 0, returnOnRisk: 0, underlyingPrice: 185 },
      { at: '2026-09-16T00:41:00Z', markValue: 262.88, unrealizedPnl: 14.88, returnOnRisk: 0.06, underlyingPrice: 185.6 },
      { at: '2026-09-16T00:47:59Z', markValue: 279, unrealizedPnl: 31, returnOnRisk: 0.125, underlyingPrice: 186.2 },
    ],
    probabilityTargetBeforeStop: 0.538,
    probabilityStopBeforeTarget: 0.173,
    probabilityAuthorityLevel: 'SCENARIO_EVALUATED',
    probabilityUpdatedAt: '2026-09-16T00:47:59Z',
  }]
  return view
}

export function authoritativeHybridPositionTestView(): PredictiveTradeView {
  const view = authoritativePositionTestView()
  view.provenance.dataState = 'HYBRID_READ_ONLY'
  view.provenance.label = 'RECORDED MARKET + RECONCILED LIVE BROKER ACCOUNT · READ ONLY'
  view.operatingContext.connectionState = 'CONNECTED'
  view.operatingContext.latencyMs = 18
  view.operatingContext.latencySource = 'BROKER_ROUND_TRIP'
  view.operatingContext.measuredAt = '2026-09-16T14:40:00Z'
  view.positions = [{
    ...view.positions[0],
    positionId: 'broker/external-1',
    source: 'LIVE',
    structure: 'BROKER Equity Option · POLICY UNASSIGNED',
    quantity: -1.5,
    status: 'OPEN_UNMANAGED',
    managerAction: 'MANAGEMENT_BLOCKED',
    executionInstruction: 'ASSIGN_LINEAGE_AND_EXIT_POLICY_BEFORE_MANAGEMENT',
    policyVersion: 'UNASSIGNED_EXTERNAL_POSITION',
    reasonCodes: ['UNMANAGED_EXTERNAL_POSITION', 'NO_TASTY6_LINEAGE', 'NO_EXIT_POLICY'],
    predictionId: 'BROKER_EXTERNAL_UNATTRIBUTED',
    candidateId: 'BROKER_EXTERNAL_UNATTRIBUTED',
    legs: undefined,
    markHistory: undefined,
    probabilityTargetBeforeStop: null,
    probabilityStopBeforeTarget: null,
    probabilityAuthorityLevel: null,
    probabilityUpdatedAt: null,
  }]
  return view
}
