import { describe, expect, it } from 'vitest'
import { defaultStrategyKey } from '../src/app/App'
import type { StrategyOpportunityView } from '../src/domain/view'

function opportunity(kind: StrategyOpportunityView['kind'], score: number, disposition: 'SHADOW_PASS' | 'SHADOW_REJECT'): StrategyOpportunityView {
  const bullish = kind === 'LONG_CALL' || kind === 'BULL_CALL_DEBIT' || kind === 'BULL_PUT_CREDIT'
  return {
    opportunityId: `opportunity-${kind}`,
    strategyKey: `strategy-${kind}`,
    candidateId: `candidate-${kind}`,
    forecastAcceptanceId: 'acceptance',
    scenarioSetId: 'scenario',
    authorityLevel: 'SCENARIO_EVALUATED',
    kind,
    expiration: '2026-09-24',
    legs: [{
      contractId: `contract-${kind}`,
      action: 'BUY',
      side: bullish ? 'CALL' : 'PUT',
      strike: 100,
      quantity: 1,
    }],
    modeledProbabilityProfit: 0.60,
    calibratedProbabilityProfit: null,
    probabilityTarget: 0.40,
    probabilityStop: 0.20,
    expectedPnl: 20,
    expectedReturnOnRisk: 0.10,
    expectedShortfall05: -50,
    maxLoss: 100,
    maxProfit: null,
    liquidityScore: 90,
    fillUncertainty: 2,
    rankingLabels: ['BEST_BALANCED'],
    rankingScore: score,
    rankingPolicyVersion: 'test',
    forecastFit: 'MATCH',
    tradeQualification: {
      qualificationId: `qualification-${kind}`,
      opportunityId: `opportunity-${kind}`,
      candidateId: `candidate-${kind}`,
      forecastAcceptanceId: 'acceptance',
      scenarioSetId: 'scenario',
      disposition,
      authority: 'SHADOW_ONLY_UNVALIDATED',
      overallScore: score,
      stressedExpectedPnl: 18,
      directionProbability: bullish ? 0.2 : 0.8,
      greekExposure: null,
      checks: [],
      reasonCodes: [],
      policyVersion: 'test',
    },
  }
}

describe('default strategy analysis selection', () => {
  it('does not show a balanced counter-directional call for a bearish forecast', () => {
    const call = opportunity('LONG_CALL', 0.95, 'SHADOW_REJECT')
    const put = opportunity('LONG_PUT', 0.70, 'SHADOW_PASS')
    expect(defaultStrategyKey([call, put], 'NONE', 0.15)).toBe(put.strategyKey)
  })

  it('honors an explicitly advised family before analytical ranking', () => {
    const call = opportunity('LONG_CALL', 0.70, 'SHADOW_PASS')
    const put = opportunity('LONG_PUT', 0.95, 'SHADOW_PASS')
    expect(defaultStrategyKey([put, call], 'LONG_CALL', 0.15)).toBe(call.strategyKey)
  })
})
