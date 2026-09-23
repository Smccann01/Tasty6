/** TastyCast V4 research contracts. Not consumed by the operator TastyCast panel. */

export const V4_CONTRACT_VERSION = 'TASTYCAST_V4_MODEL_FORECAST_V1'
export const V4_SERVED_CONTRACT_VERSION = 'TASTYCAST_V4_SERVED_FORECAST_V1'
export const V3_CONTROL_CAMPAIGN_ID = 'TASTYCAST_V3_CONTROL_FREEZE'

export type V3ControlId = 'A0' | 'A1' | 'A2' | 'A3' | 'A4' | 'A5'

export type ModelFamily =
  | 'ANALYTICAL_FIRST_PASSAGE'
  | 'EMPIRICAL_HAZARD'
  | 'CONDITIONAL_HAZARD'
  | 'SHADOW_ROUTER'
  | 'COMPETING_RISK'
  | 'JOINT_PRICE_IV'
  | 'STATE_SPACE'
  | 'REGIME_SPECIALIST'
  | 'CROSS_SECTIONAL'
  | 'HISTORICAL_ANALOG'
  | 'TEMPORAL'
  | 'FOUNDATION'

export type V4ModelStatus = 'AVAILABLE' | 'WARMING' | 'STALE' | 'UNAVAILABLE' | 'REJECTED_ARTIFACT'
export type ServedAcceptanceState = 'NORMAL' | 'DEGRADED' | 'ABSTAIN'
export type SessionPhase =
  | 'PREMARKET'
  | 'OPEN_0_15'
  | 'OPEN_15_30'
  | 'OPEN_30_60'
  | 'MORNING_60_120'
  | 'MIDDAY'
  | 'AFTERNOON'
  | 'POWER_HOUR'
  | 'AFTER_HOURS'
  | 'UNKNOWN_SESSION_PHASE'

export interface ModelIdentity {
  forecastId: string
  campaignId: string
  modelId: string
  modelFamily: ModelFamily
  modelVersion: string
  modelArtifactHash: string
}

export interface ModelCausality {
  trainingCutoff: string
  featureCutoff: string
  decisionTimestamp: string
  featureContractVersion: string
  trainingDataHash: string
  generatedAt: string
}

export interface ModelContext {
  symbol: string
  horizonSeconds: number
  regime: string
  sessionPhase: SessionPhase
}

export interface ModelBarrierPoint {
  side: 'UPSIDE' | 'DOWNSIDE'
  price: number
  normalizedDistance: number
  probabilityTouch: number | null
  probabilityTerminalCross: number | null
  touchTimeP25Seconds: number | null
  touchTimeP50Seconds: number | null
  touchTimeP75Seconds: number | null
}

export interface ModelBarrierSurface {
  version: string
  authority: string
  points: ModelBarrierPoint[]
}

export interface TouchTimeDistribution {
  p25Seconds: number | null
  p50Seconds: number | null
  p75Seconds: number | null
}

export interface CompetingRiskPartition {
  targetFirst: number
  stopFirst: number
  neither: number
}

export interface IvForecast {
  atmIvChange: number
  skewChange: number
}

export interface ModelRawForecast {
  probabilityUp: number | null
  expectedReturn: number | null
  returnQuantiles: { p10: number; p25: number; p50: number; p75: number; p90: number } | null
  barrierSurface: ModelBarrierSurface | null
  touchTimeDistribution: TouchTimeDistribution | null
  competingRisk: CompetingRiskPartition | null
  ivForecast: IvForecast | null
}

export interface ModelUncertainty {
  aleatoric: number | null
  epistemic: number | null
  oodScore: number | null
  modelStatus: V4ModelStatus
}

export interface ModelAuthority {
  researchAuthority: string
  routerEligible: false
  pruningEligible: false
  authorityReason: string
}

export interface ModelForecast {
  identity: ModelIdentity
  causality: ModelCausality
  context: ModelContext
  raw: ModelRawForecast
  uncertainty: ModelUncertainty
  authority: ModelAuthority
}

export interface ServedForecast {
  servedId: string
  parentForecastId: string
  sourceModelForecastIds: string[]
  contractVersion: typeof V4_SERVED_CONTRACT_VERSION
  symbol: string
  decisionTimestamp: string
  horizonSeconds: number
  probabilityUp: number
  expectedReturn: number
  returnQuantiles: { p10: number; p25: number; p50: number; p75: number; p90: number }
  barrierSurfaceVersion: 'TASTYCAST_BARRIER_ANALYTICAL_V1'
  barrierSurfaceAuthority: 'ANALYTICAL_BASELINE_UNCALIBRATED'
  consensusAgreement: number
  consensusDispersion: number
  acceptanceState: ServedAcceptanceState
  acceptanceReason: string
  sourceModelCount: number
}

export interface ModelForecastSet {
  contractVersion: typeof V4_CONTRACT_VERSION
  parentForecastId: string
  symbol: string
  decisionTimestamp: string
  served: ServedForecast
  forecasts: ModelForecast[]
}

export const SKILL_MATRIX_VERSION = 'TASTYCAST_V4_SKILL_MATRIX_V1'
export const SKILL_MATRIX_AUTHORITY = 'RESEARCH_ONLY_NO_PROMOTION_AUTHORITY'

export type SkillHierarchyLevel =
  | 'MODEL_HORIZON_REGIME_SIDE_DISTANCE_SESSION_PHASE'
  | 'MODEL_HORIZON_REGIME_SIDE_DISTANCE'
  | 'MODEL_HORIZON_SIDE_DISTANCE'
  | 'MODEL_HORIZON'
  | 'MODEL'

export type SkillCellStatus = 'INSUFFICIENT' | 'WARMING' | 'REVIEWABLE'

export interface SkillMatrixCell {
  modelId: string
  hierarchyLevel: SkillHierarchyLevel
  horizonSeconds: number | null
  regime: string | null
  side: string | null
  normalizedDistance: number | null
  sessionPhase: SessionPhase | null
  sampleCount: number
  uniqueDays: number
  meanBrier: number
  meanLogLoss: number
  calibrationError: number
  touchTimeMaeSeconds: number | null
  bestIncumbentModelId: string
  brierSkillVsBestIncumbent: number | null
  brierDeltaVsBestCi95Lower: number | null
  brierDeltaVsBestCi95Upper: number | null
  status: SkillCellStatus
}

export interface ResidualCorrelationPair {
  modelIdLeft: string
  modelIdRight: string
  sampleCount: number
  uniqueDays: number
  residualCorrelation: number
}

export interface SkillMatrixArtifact {
  schemaVersion: 1
  version: typeof SKILL_MATRIX_VERSION
  status: 'RESEARCH_ONLY'
  authority: typeof SKILL_MATRIX_AUTHORITY
  generatedAt: string
  trainingCutoffDate: string
  evidenceDays: number
  bootstrapReplicates: number
  cells: SkillMatrixCell[]
}

export const V4_CAMPAIGN_STATE_VERSION = 'TASTYCAST_V4_CAMPAIGN_STATE_V1'
export const V4_CAMPAIGN_STATE_AUTHORITY = 'NO_PROMOTION_AUTHORITY'

export type CampaignDefinitionStatus = 'EXAMPLE_NOT_STARTED' | 'EXPERIMENTAL' | 'FROZEN'
export type CampaignLifecycle =
  | 'EXPERIMENTAL'
  | 'SHADOW'
  | 'EVIDENCE_ACCUMULATING'
  | 'REVIEWABLE'
  | 'CALIBRATED_CHALLENGER'
  | 'ROUTER_ELIGIBLE'
  | 'SOFT_AUTHORITY'
  | 'HARD_AUTHORITY'
export type PrimaryMetric = 'BRIER_SKILL_VS_BEST_INCUMBENT'
export type GateStatus = 'PASS' | 'FAIL' | 'NOT_EVALUATED'

export interface V4CampaignManifest {
  schemaVersion: 1
  campaignId: string
  status: CampaignDefinitionStatus
  challengerModelId: string
  challengerModelVersion: string
  featureVersion: string
  trainingCutoff: string
  controlModelIds: V3ControlId[]
  primaryMetric: PrimaryMetric
  minimumEffectSize: number
  alpha: number
  secondaryMetrics: Array<'TOUCH_TIME_MAE' | 'CALIBRATION_ERROR'>
  maximumFalseTouchPruneRate: number
  maximumRealizedFalseEconomicPruneRate: number
  touchTimeNoninferiority: number
  catastrophicSliceSkillFloor: number
  eligiblePopulations: string[]
  segments: string[]
  reviewCheckpoints: number[]
  minimumUniqueDays: number
  minimumSamples: number
  latencyCeilingMs: number
  rssCeilingBytes: number
  maximumResidualCorrelation: number
  promotionCriteria: 'CONJUNCTIVE_ANYTIME_VALID'
  codeIdentityPolicy: string
  configurationIdentityPolicy: 'CAMPAIGN_MANIFEST_SHA256'
}

export interface V4CampaignState {
  schemaVersion: 1
  version: typeof V4_CAMPAIGN_STATE_VERSION
  status: 'EVIDENCE_ONLY'
  authority: typeof V4_CAMPAIGN_STATE_AUTHORITY
  generatedAt: string
  campaignId: string
  manifestSha256: string
  assignedLifecycle: Exclude<CampaignLifecycle, 'SOFT_AUTHORITY' | 'HARD_AUTHORITY'>
  earnedLifecycle: CampaignLifecycle
  liveTradingAuthority: 'NONE'
}
