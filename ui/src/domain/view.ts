export type DataState = 'REPLAY' | 'HYBRID_READ_ONLY' | 'LIVE_HEALTHY' | 'STALE' | 'UNAVAILABLE'
export type OptionSide = 'CALL' | 'PUT'
export type ScanMode = 'AUTO' | 'PAUSED' | 'LOCKED'
export type BrokerWriteCapability = 'NONE' | 'CONFIRMED_ONLY'
export type LiveGatewayState = 'UNAVAILABLE' | 'READY' | 'BLOCKED'
export type SpreadKind = 'BULL_CALL_DEBIT' | 'BULL_PUT_CREDIT' | 'BEAR_PUT_DEBIT' | 'BEAR_CALL_CREDIT' | 'CALL_CALENDAR_DEBIT' | 'PUT_CALENDAR_DEBIT' | 'IRON_CONDOR' | 'IRON_BUTTERFLY' | 'CALL_BUTTERFLY' | 'PUT_BUTTERFLY'
export type StrategyKind = 'LONG_CALL' | 'LONG_PUT' | SpreadKind
export type PriceEffect = 'DEBIT' | 'CREDIT'
export type MarketHours = 'NORMAL' | 'EXTENDED'
export type ExecutionMode = 'SIM' | 'LIVE'
export type BrokerEnvironment = 'PROD' | 'CERT'
export type ConnectionState = 'CONNECTED' | 'RECONNECTING' | 'DISCONNECTED' | 'REPLAY'
export type PositionSource = 'SIM' | 'LIVE'
export type ManagerAction = 'PENDING_MARK' | 'HOLD' | 'EXIT_REQUIRED' | 'CLOSE_SHORT_KEEP_LONG' | 'CLOSE_RESIDUAL_LONG' | 'MANAGEMENT_BLOCKED' | 'CLOSED'
export type EvidenceAuthorityLevel = 'REFERENCE_ONLY' | 'QUOTE_FRESH' | 'GREEKS_FRESH' | 'MODEL_ELIGIBLE' | 'SCENARIO_EVALUATED' | 'CALIBRATED' | 'VALIDATED' | 'GATE_ELIGIBLE'

export interface OperatingContextSelection {
  marketHours: MarketHours
  executionMode: ExecutionMode
  brokerEnvironment: BrokerEnvironment
}

export interface OperatingContextView extends OperatingContextSelection {
  connectionState: ConnectionState
  latencyMs: number | null
  latencySource: 'BROKER_ROUND_TRIP' | null
  measuredAt: string | null
}

export interface LiveControlView {
  brokerWriteCapability: BrokerWriteCapability
  gatewayState: LiveGatewayState
  armRequired: true
  armTtlSeconds: number
  armEndpoint: string | null
  gateDecisionId: string | null
  orderFingerprint: string | null
}

export interface PricePoint {
  minute: number
  price: number
}

export interface ForecastPoint extends PricePoint {
  p10: number
  p25: number
  p50: number
  p75: number
  p90: number
}

export type TastyCastRegime = 'TREND_UP' | 'TREND_DOWN' | 'MEAN_REVERTING' | 'HIGH_VOLATILITY' | 'LOW_VOLATILITY' | 'EVENT_SHOCK' | 'CHOP'
export type TastyCastQuality = 'HIGH' | 'MEDIUM' | 'LOW' | 'ABSTAIN'

export interface TastyCastMemberView {
  model: string
  modelVersion: string
  status: 'ACTIVE' | 'UNAVAILABLE'
  reason: string | null
  probabilityUp: number | null
  expectedReturn: number | null
  returnSigma: number | null
  weight: number
}

export interface TastyCastHorizonCalibrationView {
  version: string
  status: 'WARMING' | 'ACTIVE'
  sampleSize: number
  minimumSamples: number
  trailingRaw80Coverage: number | null
  trailingServed80Coverage: number | null
  trailingRaw50Coverage: number | null
  trailingServed50Coverage: number | null
  calibrated80HalfWidth: number | null
  calibrated50HalfWidth: number | null
}

export interface TastyCastHorizonView {
  horizonSeconds: number
  probabilityUp: number
  expectedReturn: number
  expectedPrice: number
  directionAgreement: number
  forecastDispersion: number
  members: TastyCastMemberView[]
  path: ForecastPoint[]
  calibration?: TastyCastHorizonCalibrationView
}

export type BarrierSideView = 'UPSIDE' | 'DOWNSIDE'

export interface BarrierHorizonProbabilityView {
  horizonSeconds: number
  probabilityTouch: number
  probabilityTerminalCross: number
}

export interface BarrierChallengerForecastView {
  authority: 'SHADOW_ONLY_UNCALIBRATED'
  modelVersion: string
  episodeCount: number
  probabilities: BarrierHorizonProbabilityView[]
  touchTimeP25Seconds: number | null
  touchTimeP50Seconds: number | null
  touchTimeP75Seconds: number | null
}

export interface BarrierForecastView {
  side: BarrierSideView
  price: number
  normalizedDistance: number
  probabilities: BarrierHorizonProbabilityView[]
  touchTimeP25Seconds: number | null
  touchTimeP50Seconds: number | null
  touchTimeP75Seconds: number | null
  challenger?: BarrierChallengerForecastView
}

export interface BarrierSurfaceView {
  version: string
  authority: 'ANALYTICAL_BASELINE_UNCALIBRATED'
  referenceHorizonSeconds: number
  referenceVolatility: number
  barriers: BarrierForecastView[]
}

export interface StrikeCrossingForecastView {
  strike: number
  side: BarrierSideView
  normalizedDistance: number
  probabilities: BarrierHorizonProbabilityView[]
  touchTimeP25Seconds: number | null
  touchTimeP50Seconds: number | null
  touchTimeP75Seconds: number | null
  authority: 'ANALYTICAL_BASELINE_UNCALIBRATED'
  modelVersion: string
  challenger?: BarrierChallengerForecastView
}

export interface TastyCastView {
  forecastId: string
  symbol: string
  decisionTimestamp: string
  sourceSnapshotId: string
  sourcePriceTimestamp: string
  sourcePrice: number
  sourceSampleCount: number
  sourceAgeMs: number
  regime: TastyCastRegime
  regimeConfidence: number
  quality: TastyCastQuality
  qualityReason: string
  ensembleVersion: string
  weightPolicyVersion: string
  calibrationVersion: string
  calibrationSnapshotId?: string
  barrierSurface?: BarrierSurfaceView
  strikeMap?: StrikeCrossingForecastView[]
  horizons: TastyCastHorizonView[]
}

export type ForecastAcceptanceDisposition = 'ACCEPTED_CALIBRATED' | 'ACCEPTED_UNCALIBRATED' | 'ABSTAIN'
export type ForecastAcceptanceAuthority = 'RESEARCH_ACCEPTED_UNCALIBRATED' | 'CALIBRATED_FORECAST_ACCEPTED' | 'STRIKE_GATE_ELIGIBLE' | 'ABSTAIN'
export type ForecastArchetype = 'STRONG_BULLISH' | 'MODERATE_BULLISH' | 'NEUTRAL' | 'MODERATE_BEARISH' | 'STRONG_BEARISH' | 'UNCERTAIN'

export interface ForecastAcceptanceView {
  acceptanceId: string
  forecastId: string
  horizonSeconds: number
  policyVersion: string
  disposition: ForecastAcceptanceDisposition
  authority?: ForecastAcceptanceAuthority
  researchEligible?: boolean
  strikeGateEligible?: boolean
  archetype: ForecastArchetype
  overallScore: number
  minimumScore: number
  components: {
    directionEdge: number
    calibration: number
    modelConsensus: number
    regimeConfidence: number
    dataQuality: number
  }
  reasonCodes: string[]
}

export type CompatibilityDisposition = 'PASS' | 'SHADOW_REJECT' | 'REJECT' | 'INDETERMINATE'
export type CompatibilityGateMode = 'SHADOW' | 'SOFT' | 'HARD'
export type ForecastFit = 'HIGH' | 'MEDIUM' | 'LOW' | 'INDETERMINATE'

export interface CompatibilityBarrierEvidenceView {
  level: 'ECONOMIC_BREAKEVEN' | 'STRIKE' | 'SHORT_STRIKE'
  side: 'UPSIDE' | 'DOWNSIDE'
  price: number
  normalizedDistance: number
  horizonSeconds: number
  rawProbabilityTouch: number
  probabilityTouch: number
  probabilityTerminalCross: number
  touchTimeP50Seconds: number | null
  confidenceLower: number | null
  confidenceUpper: number | null
  authority: string
  modelVersion: string
  challengerProbabilityTouch?: number
  challengerTouchTimeP50Seconds?: number
  challengerAuthority?: 'SHADOW_ONLY_UNCALIBRATED'
  challengerModelVersion?: string
}

export interface ForecastCompatibilityEvidenceView {
  compatibilityId: string
  forecastId: string
  snapshotId: string
  candidateId: string
  structureKind: StrategyKind
  objective: 'REACH_ECONOMIC_BREAKEVEN' | 'DEFEND_ECONOMIC_BREAKEVEN'
  fit: ForecastFit
  disposition: CompatibilityDisposition
  gateMode: CompatibilityGateMode
  gateEligible: boolean
  primaryBarrier: CompatibilityBarrierEvidenceView | null
  secondaryBarrier: CompatibilityBarrierEvidenceView | null
  reasonCodes: string[]
  policyVersion: string
}

export interface ForecastCompatibilitySummaryView {
  gateMode: CompatibilityGateMode
  policyVersion: string
  authority: string
  observations: number
  passes: number
  shadowRejections: number
  indeterminate: number
  gateEligible: boolean
  evidence: ForecastCompatibilityEvidenceView[]
}

export interface PnlForecastPoint {
  minute: number
  p10: number
  p25: number
  p50: number
  p75: number
  p90: number
}

export interface MoverView {
  symbol: string
  direction?: 'UP' | 'DOWN' | 'FLAT'
  rank: number
  previousRank: number
  price: number
  changePercent: number
  modelUpProbability: number | null
  freshnessMs: number
  sparkline: number[]
  status?: string
  windowSeconds?: number
}

export interface ContractView {
  candidateId: string
  scenarioSetId: string
  authorityLevel: EvidenceAuthorityLevel
  contractId: string
  comparisonPairId: string
  side: OptionSide
  strike: number
  expiration: string
  bid: number
  ask: number
  breakeven: number
  pTargetBeforeStopAfterCost: number | null
  expectedPnl: number
  expectedReturn: number
  maxLoss?: number
  delta: number
  gamma: number
  theta: number
  vega: number
  impliedVolatility: number
  quoteAgeSeconds: number
  greeksAgeSeconds: number
  liquidityScore: number
  candidateScore: number
  pricingModelVersion: string
  costPolicyVersion: string
  scenarioPolicyVersion: string
  pnlForecast: PnlForecastPoint[]
}

export interface OptionReferenceView {
  contractId: string
  side: OptionSide
  strike: number
  expiration: string
  capturedAt: string
}

export interface ContractPairView {
  pairId: string
  call: ContractView
  put: ContractView
}

/**
 * A display-only pair built from a captured chain. It proves that both contract
 * identifiers existed at the point-in-time snapshot, but carries no pricing or
 * profitability authority. The UI may draw these strike levels; it must not
 * derive premiums, breakevens, EV, or P&L fans from them.
 */
export interface OptionReferencePairView {
  pairId: string
  call: OptionReferenceView
  put: OptionReferenceView
}

export interface SpreadLegView {
  contractId: string
  action: 'BUY' | 'SELL'
  side: OptionSide
  strike: number
  quantity: number
  liquidationValue?: number | null
}

export interface SpreadView {
  evaluationId: string
  candidateId: string
  /** Mandatory on forecast-first producer versions; optional only for retained legacy replay data. */
  forecastAcceptanceId?: string
  scenarioSetId: string
  authorityLevel: EvidenceAuthorityLevel
  kind: SpreadKind
  expiration: string
  priceEffect: PriceEffect
  netPrice: number
  width: number
  breakeven: number
  maxLoss: number
  maxProfit: number
  legs?: SpreadLegView[]
  longLeg: SpreadLegView
  shortLeg: SpreadLegView
  probabilityTarget: number
  probabilityStop: number
  probabilityInvalidation: number
  probabilityTimeExit: number
  expectedPnl: number
  medianPnl: number
  pnlQuantiles: {
    p05: number
    p25: number
    p50: number
    p75: number
    p95: number
  }
  expectedShortfall05: number
  expectedReturnOnRisk: number
  liquidityScore: number
  fillUncertainty: number
  balancedScore: number | null
  rankingLabels: string[]
  playbook?: {
    templateId: string
    name: string
    horizon: 'INTRADAY' | 'SWING'
    useWhen: string
    entry: string
    exit: string
  }
  versions: {
    generator: string
    costPolicy: string
    scenarioSet: string
    exitPolicy: string
    rankingPolicy: string
  }
}

export interface StrategyOpportunityView {
  opportunityId: string
  /** Stable across ScenarioSet refreshes; suitable for preserving operator selection. */
  strategyKey: string
  candidateId: string
  /** Acceptance decision that authorized this expression. */
  forecastAcceptanceId?: string
  scenarioSetId: string
  authorityLevel: EvidenceAuthorityLevel
  kind: StrategyKind
  expiration: string
  legs: SpreadLegView[]
  probabilityTarget: number | null
  probabilityStop: number | null
  expectedPnl: number
  expectedReturnOnRisk: number
  expectedShortfall05: number | null
  maxLoss: number
  maxProfit: number | null
  liquidityScore: number
  fillUncertainty: number
  rankingLabels: Array<'BEST_DIRECTIONAL_EDGE' | 'HIGHEST_EXPECTED_VALUE' | 'BEST_RISK_EFFICIENCY' | 'BEST_BALANCED'>
  rankingScore: number
  rankingPolicyVersion: string
  forecastFit?: 'MATCH' | 'ALTERNATE' | 'MISMATCH'
  coneRelation?: 'INSIDE_80' | 'ABOVE_P50' | 'BELOW_P50'
  forecastCompatibility?: ForecastCompatibilityEvidenceView
  tradeQualification?: TradeQualificationView
  shadowHierarchicalScore?: ShadowHierarchicalScoreView
  simLearning?: SimLearningOpportunityView
}

export type SimLearningDisposition =
  | 'ALLOW'
  | 'ALLOW_REDUCED_CONFIDENCE'
  | 'REJECT_DIRECTION_UNCERTAIN'
  | 'REJECT_TARGET_UNREACHABLE'
  | 'REJECT_INVALIDATION_FIRST'
  | 'REJECT_VOLATILITY_SCENARIO'
  | 'REJECT_STRUCTURE_PROFILE'
  | 'REJECT_AFTER_COST_EDGE'

export interface SimLearningOpportunityView {
  policyVersion: string
  authority: 'SIM_ONLY_VETO_OR_REWEIGHT_NO_RISK_INCREASE'
  baselineEligible: boolean
  enhancedLaneEligible: boolean
  disposition: SimLearningDisposition
  reasonCodes: string[]
  structureRecommendationId: string | null
  structureEvidenceState: string | null
}

export interface ShadowHierarchicalScoreView {
  forecastQuality: number
  barrierCompatibility: number
  structureEconomics: number
  executionQuality: number
  portfolioRisk: number | null
  total: number
  authority: 'SHADOW_ONLY_NO_EXECUTION_AUTHORITY'
  policyVersion: string
}

export type TradeQualificationDisposition = 'SHADOW_PASS' | 'SHADOW_REJECT' | 'INDETERMINATE'
export type TradeQualificationStatus = 'PASS' | 'WARN' | 'FAIL' | 'INDETERMINATE'

export interface GreekExposureView {
  netDelta: number
  netGamma: number
  netThetaPerDay: number
  netVegaPerIvPoint: number
  expectedDirectionalPnl: number
}

export interface TradeQualificationCheckView {
  key: string
  status: TradeQualificationStatus
  score: number
  summary: string
}

export interface TradeQualificationView {
  qualificationId: string
  opportunityId: string
  candidateId: string
  forecastAcceptanceId: string
  scenarioSetId: string
  disposition: TradeQualificationDisposition
  authority: 'SHADOW_ONLY_UNVALIDATED'
  overallScore: number
  stressedExpectedPnl: number
  directionProbability: number
  greekExposure: GreekExposureView | null
  checks: TradeQualificationCheckView[]
  reasonCodes: string[]
  policyVersion: string
}

export interface PositionView {
  positionId: string
  source: PositionSource
  symbol: string
  structure: string
  quantity: number
  openedAt: string
  entryValue: number
  markValue: number | null
  unrealizedPnl: number | null
  maxLoss: number | null
  targetValue: number | null
  stopValue: number | null
  /** Soft scratch-review time; policy may hold a material loser beyond it. */
  exitDeadline: string | null
  /** Unconditional maximum-hold deadline. */
  hardExitDeadline?: string | null
  freshnessMs: number | null
  status: string
  managerAction: ManagerAction
  exitTrigger: string | null
  executionInstruction: string
  returnOnRisk: number | null
  policyVersion: string
  decisionAt: string | null
  reasonCodes: string[]
  predictionId: string
  candidateId: string
  /** Atomic position legs, when the producer has authoritative structure evidence. */
  legs?: SpreadLegView[]
  /** Bounded, causal management marks used to visualize how the trade has matured. */
  markHistory?: PositionMarkView[]
  probabilityTargetBeforeStop?: number | null
  probabilityStopBeforeTarget?: number | null
  probabilityAuthorityLevel?: EvidenceAuthorityLevel | null
  probabilityUpdatedAt?: string | null
  lossProtection?: LossProtectionView | null
}

export interface LossProtectionView {
  policyVersion: string
  reversalChainId: string
  generation: number
  maximumReversals: number
  reversalsUsed: number
  state: 'Primed' | 'LossWatch' | 'Eligible' | 'ReversalRequested' | 'Reversed' | 'Recovered' | 'Flattened' | 'Exhausted'
  oppositeDirection: 'UP' | 'DOWN'
  primedCandidateId: string
  primedAt: string
  watchReturnOnRisk: number
  triggerReturnOnRisk: number
  latestAdverseExcursionReturnOnRisk: number | null
  recoveryTargetPnl: number
}

export interface PositionMarkView {
  at: string
  markValue: number | null
  unrealizedPnl: number | null
  returnOnRisk: number | null
  underlyingPrice: number | null
}

export interface ResearchMetricView {
  population: string
  observations: number
  completed_trades: number
  wins: number
  losses: number
  win_rate: number | null
  average_win_micros: number | null
  average_loss_micros: number | null
  expectancy_micros: number | null
  expectancy_standard_error_micros?: number | null
  expectancy_ci95_lower_micros?: number | null
  expectancy_ci95_upper_micros?: number | null
  pnl_p05_micros?: number | null
  pnl_p25_micros?: number | null
  pnl_median_micros?: number | null
  pnl_p75_micros?: number | null
  pnl_p95_micros?: number | null
  expected_shortfall_5_micros?: number | null
  total_pnl_micros: number
  total_defined_risk_micros?: number
  return_on_defined_risk?: number | null
  maximum_drawdown_micros: number
  total_slippage_micros: number
  total_fees_micros: number
}

export interface ResearchTradeLegView {
  contract_id: string
  action: 'BUY' | 'SELL'
  side: OptionSide
  strike_micros: number
  quantity: number
}

export interface ResearchTradeView {
  trade_id: string
  trading_date: string
  symbol: string
  structure: string
  status: 'OPEN' | 'EXIT_PENDING' | 'CLOSED'
  result: 'OPEN' | 'WIN' | 'LOSS' | 'BREAKEVEN'
  quantity: number
  opened_at: string
  closed_at: string | null
  duration_seconds: number | null
  entry_cash_flow_micros: number
  exit_cash_flow_micros: number | null
  pnl_micros: number | null
  maximum_loss_micros: number
  return_on_defined_risk: number | null
  exit_trigger: string | null
  fees_micros: number | null
  prediction_id: string
  candidate_id: string
  policy_version: string
  legs: ResearchTradeLegView[]
}

export interface ResearchDailySummaryView {
  trading_date: string
  filled_trades: number
  completed_trades: number
  open_trades: number
  wins: number
  losses: number
  win_rate: number | null
  realized_pnl_micros: number
  expectancy_micros: number | null
  maximum_drawdown_micros: number
  total_fees_micros: number
}

export interface StrikeModelComparisonView {
  segment: string
  samples: number
  evidenceDays: number
  evidenceStatus: 'INSUFFICIENT' | 'WARMING' | 'REVIEWABLE'
  analyticalBrier: number
  challengerBrier: number
  brierSkillScore: number | null
  brierDelta: number
  brierDeltaCi95Lower: number | null
  brierDeltaCi95Upper: number | null
  analyticalTouchTimeMaeSeconds: number | null
  challengerTouchTimeMaeSeconds: number | null
}

export interface HierarchyScoreBucketView {
  minimumScore: number
  maximumScore: number
  samples: number
  wins: number
  winRate: number | null
  expectancyMicros: number | null
  totalPnlMicros: number
  authority: 'SHADOW_ONLY_NO_EXECUTION_AUTHORITY'
  population: 'CONDITIONAL_ON_SIM_SELECTION'
}

export interface StrikeModelEvidenceView {
  schemaVersion: 1
  status: 'V3_1_SHADOW_EVIDENCE'
  authority: 'NO_PROMOTION_AUTHORITY'
  generatedAt: string
  throughTradingDate: string | null
  evidenceDays: number
  minimumReviewDays: number
  challengerSamples: number
  comparison: {
    overall: StrikeModelComparisonView | null
    byDistance: StrikeModelComparisonView[]
    byHorizon: StrikeModelComparisonView[]
    bySide: StrikeModelComparisonView[]
    byRegime: StrikeModelComparisonView[]
    bySymbol: StrikeModelComparisonView[]
    bySessionPhase: StrikeModelComparisonView[]
  }
  gridMacroBrier: {
    analytical: number | null
    challenger: number | null
  }
  timeIntegratedBrier: {
    analytical: number | null
    challenger: number | null
  }
  qualification: {
    eligibleForCalibrationReview: boolean
    requiredBrierSkillScore: number
    dayBlockBootstrapReplicates: number
    confidenceRule: string
    touchTimeMaeTolerance: number
    note: string
  }
  pruning: {
    compatibilitySamples: number
    rejectedCandidates: number
    maturedRejectedCandidates: number
    falseTouchPrunes: number
    falseTouchPruneRate: number | null
    rejectedPositiveModeledEv: number
    rejectedPositiveModeledEvRate: number | null
    realizedCounterfactualTrades: number
    realizedProfitableCounterfactuals: number
    realizedFalseEconomicPruneRate: number | null
    realizedCounterfactualPnlMicros: number
    counterfactualAuthority: string
    estimatedScenarioEvaluationsSaved: number
    estimatedComputeSavedMicros: number
    estimateAuthority: string
  }
  hierarchyScoreBuckets: HierarchyScoreBucketView[]
}

export interface ResearchReportView {
  schema_version: number
  status: string
  experiment_name: string
  source_sha256: string
  code_version: string
  config_hash: string
  cost_model_version: string
  fill_policy_version: string
  observations: number
  filled_trades?: number
  daily_summaries?: ResearchDailySummaryView[]
  trades?: ResearchTradeView[]
  strike_model_evidence?: StrikeModelEvidenceView | null
  metrics: ResearchMetricView[]
}

export interface ControlPlaneSimExecutionView {
  minimumReturnOnRisk: number
  minimumExpectedPnl?: number
  minimumLiquidityScore: number
  maximumFillUncertaintyBps: number
  maximumCandidateLoss: number
  maximumTotalDefinedRisk: number
  maximumOpenPositions: number
  maximumDailySelectedOrders: number
  maximumDailyLoss: number
  symbolCooldownSeconds: number
  minimumEntryStopHeadroomReturnOnRisk?: number
  effectiveMinimumEntryLiquidationReturnOnRisk?: number
}

export interface ControlPlaneForecastTradeView {
  version: string
  profitTargetReturnOnRisk: number
  stopLossReturnOnRisk: number
  holdFloorSeconds: number
  holdCeilingSeconds: number
  invalidationMarks: number
  invalidationGraceSeconds?: number
  ranking: {
    expectedValue: number
    directionalEdge: number
    returnOnRisk: number
    liquidity: number
  }
}

export interface ControlPlaneTeacherLessonView {
  lessonId: string
  issuedAt: string
  issuer: string
  reason: string
  kind: string
  symbol?: string | null
  structure?: string | null
  preferCredit?: boolean | null
  minTargetEdge?: number | null
  seekWeight?: number | null
  note?: string | null
  until?: string | null
}

export interface ControlPlaneTeacherView {
  version: string
  activeLessons: ControlPlaneTeacherLessonView[]
  lastLessonAt?: string | null
  lastIssuer?: string | null
}

export interface ControlPlaneOverlayView {
  present: boolean
  authority?: string
  appliedAt?: string
  commandId?: string
  reason?: string
  fields?: Partial<ControlPlaneSimExecutionView> & { forecastTrade?: ControlPlaneForecastTradeView }
}

export interface CompatibilityCounterfactualPopulationView {
  authority: string
  policyVersion: string
  samplingPolicy: string
  submitted: number
  filled: number
  completed: number
  open: number
  pending: number
}

export interface AdmissionExplorationPopulationView extends CompatibilityCounterfactualPopulationView {
  censored: number
  trigger?: string
  maximumOpenOrPending?: number
  maximumCandidatesPerFrame?: number
  maximumPairsPerFrame?: number
  maximumCellsPerLayer?: number
  checkpointHorizonsSeconds?: number[]
  pairsSubmitted?: number
  pairsFilled?: number
  pendingPairFragments?: number
  rawOutcomesPersisted?: number
  onlineLearner?: {
    schemaVersion: number
    policyVersion: string
    authority: string
    rawOutcomesDiscarded: number
    pairsCompleted?: number
    pairCheckpointsCompleted?: number
    checkpointOutcomesDiscarded?: number
    primaryProfitable?: number
    mirrorProfitable?: number
    bothProfitable?: number
    bothLost?: number
    neitherProfitable?: number
    primaryRelativeWins?: number
    mirrorRelativeWins?: number
    relativeTies?: number
    cells: Record<string, {
      completed: number
      wins: number
      losses: number
      breakeven: number
      realizedPnlMicros: number
      realizedReturnOnRiskSum: number
    }>
    pairCells?: Record<string, {
      completed: number
      primaryProfitable: number
      mirrorProfitable: number
      bothProfitable: number
      bothLost: number
      neitherProfitable: number
      primaryRelativeWins: number
      mirrorRelativeWins: number
      relativeTies: number
      primaryRealizedPnlMicros: number
      mirrorRealizedPnlMicros: number
      pairNetPnlMicros: number
      primaryRealizedReturnOnRiskSum?: number
      mirrorRealizedReturnOnRiskSum?: number
    }>
    hierarchicalCells?: Record<string, {
      completed: number
      primaryProfitable: number
      mirrorProfitable: number
      bothProfitable: number
      bothLost: number
      neitherProfitable: number
      primaryRelativeWins: number
      mirrorRelativeWins: number
      relativeTies: number
      primaryRealizedPnlMicros: number
      mirrorRealizedPnlMicros: number
      pairNetPnlMicros: number
      primaryRealizedReturnOnRiskSum: number
      mirrorRealizedReturnOnRiskSum: number
    }>
  }
  promotionState: 'SHADOW_ONLY_COLLECTING_EVIDENCE' | 'REVIEW_ELIGIBLE' | 'RETIRED_LEGACY_ADMISSION_RESEARCH_ONLY' | 'RAM_ONLY_RESEARCH_NO_EXECUTION_AUTHORITY'
}

export interface ControlPlanePolicyView {
  bundleVersion: string
  bundleHash: string
  forecastAcceptanceVersion: string
  optionAuthorityVersion: string
  compatibilityVersion: string
  qualificationVersion: string
  simExecutionVersion: string
  fillVersion: string
  positionVersion: string
  forecastTradeVersion?: string
  simExecution: ControlPlaneSimExecutionView
  compiledSimExecution?: ControlPlaneSimExecutionView
  forecastTrade?: ControlPlaneForecastTradeView
  compiledForecastTrade?: ControlPlaneForecastTradeView
  overlay?: ControlPlaneOverlayView
}

export interface DecisionFunnelView {
  forecastAccepted: number
  forecastRejected: number
  optionEvaluations: number
  selected: number
  filled: number
  open: number
  closed: number
  rejectionReasons: Record<string, number>
}

export interface CounterfactualPolicyView {
  policy: string
  minimumDirectionalEdge: number
  minimumReturnOnRisk: number
  eligibleNow: number
}

export interface FastEntryControlView {
  runtimeVersion: string
  activationState: 'SIM_LEARNING_ACTIVE' | 'QUALIFIED_SIM_ACTIVE'
  auditMode?: 'RAM_JOURNAL' | 'DISCARD_AFTER_DECISION'
  focus: {
    watch: string[]
    hot: string[]
    attack: string[]
    allocator_version: string
  } | null
  oiLandscapeSymbols: string[]
  magazineGeneration: string | null
  magazineBuiltAt: string | null
  armed: number
  staged: number
  blocked: number
  blockReasons: Record<string, number>
  decisionTraces: DecisionTraceView[]
  warmBuildInFlight: boolean
  warmBuildFailures: number
  pendingTraceAudits: number
  traceAuditOverflows: number
  medianRawCrossingToQualifiedMs: number | null
  p95IngestToDecisionMs: number | null
  p99HotEvaluationMicros: number | null
  p95DecisionToSubmitMs: number | null
  fireDecisions: number
  shadowEligible: number
  simSubmissions: number
  authority: string
}

export type DecisionTraceLane = 'SYSTEM' | 'ATTENTION' | 'WARM' | 'WAVE' | 'FIRE' | 'EXECUTION' | 'POSITION'
export type DecisionTraceStage = 'SOURCE_HEALTH' | 'DISCOVERED' | 'WATCHED' | 'HOT' | 'ATTACK' | 'CANDIDATE_BUILT' | 'STAGED' | 'ARMED' | 'WAVE_DETECTED' | 'TRIGGERED' | 'FIRE_ELIGIBLE' | 'SUBMITTED' | 'FILLED' | 'MANAGED' | 'CLOSED'
export type DecisionTraceStatus = 'NOT_REACHED' | 'WAITING' | 'READY' | 'PASSED' | 'BLOCKED' | 'TERMINAL'
export type DecisionBlockerClass = 'SYSTEM' | 'DATA' | 'ATTENTION' | 'WARM' | 'POLICY' | 'TRIGGER' | 'FIRE' | 'RISK' | 'EXECUTION'

export interface DecisionTraceFactView {
  name: string
  observed: number | null
  required: number | null
  unit: string | null
  value: string | null
}

export interface DecisionTraceBlockerView {
  code: string
  class: DecisionBlockerClass
  lane: DecisionTraceLane
  stage: DecisionTraceStage
  facts: DecisionTraceFactView[]
  retryCondition: string | null
  sourceId: string | null
  policyVersion: string
}

export interface DecisionTraceStageView {
  lane: DecisionTraceLane
  stage: DecisionTraceStage
  status: DecisionTraceStatus
  enteredAt: string
  lastEvaluatedAt: string
  exitedAt: string | null
  reasonCodes: string[]
  facts: DecisionTraceFactView[]
  sourceIds: string[]
  policyVersion: string
}

export interface DecisionCandidateTraceView {
  stagedCandidateId: string
  armedTicketId: string | null
  direction: string
  structure: string
  state: string
  quoteAgeMs: number | null
  greeksAgeMs: number | null
  considerAgeMs: number
  expectedNetEdge: number
  blockers: DecisionTraceBlockerView[]
  primaryBlocker: DecisionTraceBlockerView | null
}

export interface DecisionTraceView {
  schemaVersion: 1
  symbol: string
  observedAt: string
  disposition: string
  stages: DecisionTraceStageView[]
  recentTransitions: DecisionTraceStageView[]
  candidates: DecisionCandidateTraceView[]
  blockers: DecisionTraceBlockerView[]
  primaryBlocker: DecisionTraceBlockerView | null
  nextCondition: string
  lineage: {
    sourceSnapshotId: string | null
    actionSnapshotId: string | null
    waveId: string | null
    magazineGenerationId: string | null
    stagedCandidateId: string | null
    armedTicketId: string | null
    hotTriggerId: string | null
    fireDecisionId: string | null
    candidateId: string | null
    orderId: string | null
    positionId: string | null
  }
  policyVersions: Record<string, string>
  traceComplete: boolean
  authority: string
}

export type SensorEvidenceTag = 'REAL' | 'PROXY' | 'MISSING'

export interface ControlPlaneSensorView {
  version: string
  selectorVersion: string
  symbol: string
  asOf: string
  metricsCachedAt: string | null
  metricsFresh: boolean
  direction: string
  directionScore: number
  volLevel: string
  volTrend: string
  event: string
  tradable: boolean
  shock: boolean
  sizeMult: number
  noTrade: boolean
  primaryTemplateId: string | null
  alternateTemplateId: string | null
  evidence: {
    ivRank: SensorEvidenceTag
    ivMinusHv: SensorEvidenceTag
    liquidity: SensorEvidenceTag
    earnings: SensorEvidenceTag
    macro: SensorEvidenceTag
    dailyTrend: SensorEvidenceTag
    momentumAtr: SensorEvidenceTag
    indexContext: SensorEvidenceTag
    vix: SensorEvidenceTag
    tradability: SensorEvidenceTag
  }
  reasons: string[]
}

export type ControlSafetyMode = 'NOMINAL' | 'DEGRADED' | 'HALT' | 'RECOVERY'
export type ControlMissionMode = 'STANDBY' | 'SEARCH' | 'TREND_ATTACK' | 'RANGE_HARVEST' | 'LONG_CONVEXITY' | 'MANAGE_ONLY'
export type ControlAuthority = 'ADVISORY' | 'BOUNDED_SIM'
export type ControlIntent = 'CAPITAL_PRESERVATION' | 'BALANCED' | 'OPPORTUNITY_CAPTURE' | 'RESEARCH'

export interface ControlSetpointsView {
  allowedStrategyFamilies: string[]
  sizeMultiplier: number
  minimumExpectedPnl: number
  minimumReturnOnRisk: number
  minimumFillProbability: number
  entryStyle: 'DISABLED' | 'RESTING_LIMIT' | 'BOUNDED_MARKETABLE_LIMIT'
  orderTtlSeconds: number
  maximumReprices: number
  attention: {
    watchCapacity: number
    hotCapacity: number
    attackCapacity: number
    watchMinimumScore: number
    hotMinimumScore: number
    attackMinimumScore: number
  }
  managementPolicy: string
  hedgeMode: 'OFF' | 'SHADOW' | 'SIM'
}

export interface ControlProfileView {
  profileId: string
  profileHash: string
  safetyMode: ControlSafetyMode
  missionMode: ControlMissionMode
  setpoints: ControlSetpointsView
}

export interface FlightControlView {
  schemaVersion: number
  policyVersion: string
  authority: ControlAuthority
  operatorIntent: ControlIntent
  observedAt: string
  safetyMode: ControlSafetyMode
  missionMode: ControlMissionMode
  commandedSafetyMode: ControlSafetyMode
  commandedMissionMode: ControlMissionMode
  activeProfile: ControlProfileView
  commandedProfile: ControlProfileView
  applied: boolean
  transitionPending: boolean
  confirmationFrames: number
  reasonCodes: string[]
  nextCondition: string
  interlocks: Array<{ code: string; engaged: boolean; hard: boolean; detail: string }>
  recentTransitions: Array<{
    transitionedAt: string
    fromSafety: ControlSafetyMode
    toSafety: ControlSafetyMode
    fromMission: ControlMissionMode
    toMission: ControlMissionMode
    fromProfileId: string
    toProfileId: string
    reasonCodes: string[]
    emergency: boolean
  }>
  brokerWriteCapability: 'NONE'
}

export interface ControlPlaneView {
  schemaVersion: number
  runId: string
  generatedAt: string
  engine: {
    state: 'ACTIVE' | 'PAUSED' | 'RECOVERING' | 'STOPPED'
    sourceLagMs: number
    recovery: boolean
    performanceMode: 'NORMAL' | 'DEGRADED' | 'OVERLOAD'
    newEntriesPaused: boolean
    operatorPaused?: boolean
    auditBackpressurePaused?: boolean
    controlPaused?: boolean
    brokerWriteCapability: 'NONE' | 'CONFIRMED_ONLY'
  }
  flightControl?: FlightControlView
  policy: ControlPlanePolicyView
  teacher?: ControlPlaneTeacherView
  funnel: DecisionFunnelView
  counterfactuals: CounterfactualPolicyView[]
  managementShadow: Array<{
    positionId: string
    disposition: 'HOLD' | 'FORECAST_DECAY' | 'FORECAST_INVALIDATED' | 'INSUFFICIENT_EVIDENCE'
    probabilityTargetBeforeStop: number | null
    probabilityStopBeforeTarget: number | null
    directionalEdge: number | null
  }>
  pendingOrders: Array<{
    orderId: string
    symbol: string
    state: 'SUBMITTED' | 'ACKNOWLEDGED' | 'PARTIALLY_FILLED'
  }>
  compatibilityCounterfactualPopulation?: CompatibilityCounterfactualPopulationView
  admissionExplorationPopulation?: AdmissionExplorationPopulationView
  fastEntry?: FastEntryControlView
  sensor?: ControlPlaneSensorView
  operator: {
    authority: 'READ_ONLY' | 'AUDITED_SIM_OPERATIONS'
    endpoint: string | null
    supportedCommands: string[]
  }
}

export type WaveStateView = 'DORMANT' | 'IGNITION_UP' | 'IGNITION_DOWN' | 'EXPANSION_UP' | 'EXPANSION_DOWN' | 'CONTINUATION_UP' | 'CONTINUATION_DOWN' | 'EXHAUSTION_UP' | 'EXHAUSTION_DOWN' | 'REVERSAL_UP' | 'REVERSAL_DOWN' | 'CHOP' | 'TERMINATED'

export interface WaveProbabilityView {
  horizon_seconds: number
  probability: number
}

export interface WaveTraderView {
  activation?: {
    activation_id: string
    execution_scope: 'SIM_OPERATING_SELECTION_GATE'
    authority: 'QUALIFIED_SIM_ACTIVATION_NO_BROKER_WRITE_AUTHORITY'
  }
  action: {
    symbol: string
    observed_at: string
    score: number
    state: 'QUIET' | 'BUILDING' | 'SURGING'
    direction_bias: 'DOWN' | 'NONE' | 'UP'
    liquidity_score: number
    reason_codes: string[]
    authority: 'SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY'
  }
  wave: {
    wave_id: string | null
    symbol: string
    observed_at: string
    state: WaveStateView
    direction: 'DOWN' | 'NONE' | 'UP'
    condition: 'IGNITION' | 'BREAKOUT_EXPANSION' | 'MOMENTUM_CONTINUATION' | 'SQUEEZE_EXPANSION' | 'EXHAUSTION_REVERSAL' | 'CHOP_NO_EDGE'
    reason_codes: string[]
    authority: 'SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY'
  }
  forecast: null | {
    wave_id: string
    forecast_at: string
    wave_age_seconds: number
    continuation: WaveProbabilityView[]
    exhaustion: WaveProbabilityView[]
    reversal: WaveProbabilityView[]
    expected_remaining_mfe_bps: number
    expected_remaining_mae_bps: number
    predicted_peak_seconds: number
    expected_remaining_seconds: number
    quality: 'LOW' | 'MEDIUM' | 'HIGH'
    confidence: number
    authority: 'SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY'
  }
  attack: {
    disposition: 'OBSERVE_ONLY' | 'REJECTED' | 'SIM_ELIGIBLE'
    reason_codes: string[]
    authority: 'SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY'
  }
  authority: 'SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY'
}

export interface WaveChartVolumePointView {
  minute: number
  volume: number
  relativeVolume: number
  volumeVelocityZ: number
}

export interface WaveChartHorizonView {
  horizonSeconds: 60 | 300 | 900 | 1800
  role: 'IGNITION' | 'PRIMARY' | 'CONTEXT'
  probabilityUp: number
  directionAgreement: number
  forecastPath: ForecastPoint[]
  targetLevel: number | null
  adverseLevel: number | null
  probabilityTargetFirst: number | null
  probabilityAdverseFirst: number | null
  probabilityNeither: number | null
  continuationProbability: number | null
}

export interface WaveChartView {
  schemaVersion: 2
  contractVersion: 'WAVE_CHART_V2'
  authority: 'DISPLAY_ONLY_AUTHORITATIVE_EVIDENCE_NO_EXECUTION_AUTHORITY'
  symbol: string
  currentPrice: number
  observedAt: string
  defaultHorizonSeconds: 300
  maximumWaveHoldSeconds: 600
  actualHistory: PricePoint[]
  volumeHistory: WaveChartVolumePointView[]
  horizons: WaveChartHorizonView[]
  wave: null | {
    waveId: string | null
    state: WaveStateView
    direction: 'DOWN' | 'NONE' | 'UP'
    condition: 'IGNITION' | 'BREAKOUT_EXPANSION' | 'MOMENTUM_CONTINUATION' | 'SQUEEZE_EXPANSION' | 'EXHAUSTION_REVERSAL' | 'CHOP_NO_EDGE'
    waveAgeSeconds: number | null
    confidence: number | null
    expectedRemainingMfeBps: number | null
    expectedRemainingMaeBps: number | null
    predictedPeakSeconds: number | null
    expectedRemainingSeconds: number | null
    expectedPeakAt: string | null
    expectedPeakMinute: number | null
    expectedPeakPrice: number | null
    quality: 'LOW' | 'MEDIUM' | 'HIGH' | null
    reasonCodes: string[]
  }
  oiZones: Array<{
    side: 'CALL' | 'PUT'
    lowerPrice: number
    upperPrice: number
    openInterest: number
    expiration: string
    label: string
  }>
  selectedAttack: StrategyOpportunityView | null
}

export interface PredictiveTradeView {
  provenance: {
    dataState: DataState
    label: string
    generatedAt: string
  }
  liveControl: LiveControlView
  operatingContext: OperatingContextView
  availability: {
    marketData: string
    movers: string
    prediction: string
    options: string
    spreads: string
    positions: string
    /** Process capability, separate from the selected SIM/LIVE operating label. */
    simulation?: string
  }
  symbol: string
  snapshotId: string
  predictionId: string | null
  decisionTimestamp: string
  horizonMinutes: number | null
  underlyingPrice: number
  modelUpProbability: number | null
  confidence: number | null
  calibrationVersion: string | null
  modelVersion: string | null
  freshnessMs: number
  marketState: string | null
  actual: PricePoint[]
  forecast: ForecastPoint[]
  movers: MoverView[]
  optionChain?: OptionReferenceView[]
  contracts: ContractView[]
  spreads: SpreadView[]
  strategyOpportunities?: StrategyOpportunityView[]
  positions: PositionView[]
  tastycast?: TastyCastView
  waveTrader?: WaveTraderView
  waveChart?: WaveChartView
  forecastAcceptance?: ForecastAcceptanceView
  forecastCompatibility?: ForecastCompatibilitySummaryView
  research?: ResearchReportView
  v4ForecastCenter?: V4ForecastCenterView
  structureAdvice?: ForecastStructureAdviceView
  runState?: RunStateView
  discoveryUniverse?: string[]
  controlPlane?: ControlPlaneView
}

export type StructureKind =
  | 'LONG_CALL'
  | 'LONG_PUT'
  | 'BULL_CALL_DEBIT'
  | 'BULL_PUT_CREDIT'
  | 'BEAR_PUT_DEBIT'
  | 'BEAR_CALL_CREDIT'
  | 'NONE'

export type RunDirection = 'RUN_UP' | 'RUN_DOWN' | 'NONE'

export interface RunStateView {
  policyVersion: 'TASTY6_RUN_DETECTOR_V1'
  state: RunDirection
  reasonCodes: string[]
  regime: TastyCastRegime
  momentumExpectedReturn: number | null
  horizonSeconds: number
}

export interface ForecastStructureAdviceView {
  schemaVersion: 1
  policyVersion: 'TASTYCAST_STRUCTURE_ADVICE_V1' | 'TASTYCAST_STRUCTURE_ADVICE_V2' | 'TASTYCAST_STRUCTURE_ADVICE_V3_MAGAZINE_STAGING'
  authority: 'SHADOW_STRUCTURE_ADVICE_NO_EXECUTION_AUTHORITY'
  forecastId: string
  horizonSeconds: number
  archetype: ForecastArchetype
  advisedKind: StructureKind
  alternateKind: StructureKind | null
  gate: 'EXPRESSIONS_OPEN' | 'EXPRESSIONS_CLOSED'
  reasonCodes: string[]
  servedEvidence: {
    probabilityUp: number
    directionEdge: number
    upsideTouch: number | null
    downsideTouch: number | null
    regime: string
  }
  v4Notes: Array<{ modelId: string; note: string }>
}

export interface V4ForecastCenterModelView {
  modelId: string
  name: string
  status: 'AVAILABLE' | 'UNAVAILABLE'
  authority: string
  probabilityTouch: number | null
  skillStatus: 'INSUFFICIENT' | 'WARMING' | 'REVIEWABLE' | null
  uniqueDays: number | null
  sampleCount: number | null
  meanBrier: number | null
  brierSkillVsBestIncumbent: number | null
  bestIncumbentModelId: string | null
}

export interface V4ForecastCenterView {
  schemaVersion: 1
  status: 'RESEARCH_ONLY'
  authority: 'RESEARCH_ONLY_NO_PROMOTION_AUTHORITY'
  pruningAuthorized: false
  liveTradingAuthority: 'NONE'
  generatedAt: string
  symbol: string | null
  decisionTimestamp: string | null
  parentForecastId: string | null
  horizonSeconds: number
  models: V4ForecastCenterModelView[]
  competingRisk: { targetFirst: number; stopFirst: number; neither: number } | null
  ivForecast: { atmIvChange: number; skewChange: number } | null
  skill: {
    trainingCutoffDate: string | null
    evidenceDays: number | null
  }
  campaign: {
    present: boolean
    campaignId: string | null
    assignedLifecycle: string | null
    eValue: number | null
    anytimeValidRejectNull: boolean | null
    brierSkillVsBest: number | null
  }
}
