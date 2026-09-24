import { render, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { parseAuthoritativeView } from '../src/adapters/authoritativeAdapter'
import { DecisionRail } from '../src/components/DecisionRail'
import type { ForecastStructureAdviceView } from '../src/domain/view'
import { marketOnlyTestView } from './support/authoritativeView'

function advice(kind: ForecastStructureAdviceView['advisedKind'], gate: ForecastStructureAdviceView['gate']): ForecastStructureAdviceView {
  return {
    schemaVersion: 1,
    policyVersion: 'TASTYCAST_STRUCTURE_ADVICE_V1',
    authority: 'SHADOW_STRUCTURE_ADVICE_NO_EXECUTION_AUTHORITY',
    forecastId: 'test-prediction',
    horizonSeconds: 300,
    archetype: kind === 'NONE' ? 'NEUTRAL' : 'MODERATE_BULLISH',
    advisedKind: kind,
    alternateKind: kind === 'NONE' ? null : 'BULL_CALL_DEBIT',
    gate,
    reasonCodes: kind === 'NONE' ? ['DIRECTION_EDGE_BELOW_10_PERCENT', 'STRUCTURE_NONE_WHILE_EXPRESSIONS_CLOSED'] : ['STRUCTURE_FROM_SERVED_ARCHETYPE'],
    servedEvidence: {
      probabilityUp: kind === 'NONE' ? 0.507 : 0.62,
      directionEdge: kind === 'NONE' ? 0.014 : 0.24,
      upsideTouch: 0.43,
      downsideTouch: 0.22,
      regime: 'CHOP',
    },
    v4Notes: kind === 'NONE' ? [] : [{ modelId: 'A4', note: 'Target-first is elevated; debit is more consistent than a wide credit.' }],
  }
}

describe('DecisionRail structure advice', () => {
  it('names none when the forecast closes expression search', () => {
    const view = marketOnlyTestView()
    view.predictionId = 'test-prediction'
    view.structureAdvice = advice('NONE', 'EXPRESSIONS_CLOSED')
    render(<DecisionRail view={view} />)
    expect(screen.getByText('NONE')).toBeInTheDocument()
    expect(screen.getByText('V1 CLOSED')).toBeInTheDocument()
    expect(screen.getByText('Forecast said none')).toBeInTheDocument()
    expect(screen.getAllByText(/DIRECTION EDGE BELOW 10 PERCENT/i).length).toBeGreaterThan(0)
  })

  it('keeps V4 notes research-only when a family is advised', () => {
    const view = marketOnlyTestView()
    view.predictionId = 'test-prediction'
    view.structureAdvice = advice('BULL_PUT_CREDIT', 'EXPRESSIONS_OPEN')
    render(<DecisionRail view={view} />)
    expect(screen.getByText('BULL PUT CREDIT')).toBeInTheDocument()
    expect(screen.getByText('V1 ACCEPTED')).toBeInTheDocument()
    expect(screen.getByText('RESEARCH ONLY')).toBeInTheDocument()
    expect(screen.getByText(/A4 · Target-first/)).toBeInTheDocument()
  })

  it('accepts optional structure advice and rejects a tradable kind while the gate is closed', () => {
    const view = marketOnlyTestView()
    view.predictionId = 'test-prediction'
    view.structureAdvice = advice('NONE', 'EXPRESSIONS_CLOSED')
    expect(parseAuthoritativeView(view).structureAdvice?.advisedKind).toBe('NONE')
    view.structureAdvice.policyVersion = 'TASTYCAST_STRUCTURE_ADVICE_V3_MAGAZINE_STAGING'
    expect(parseAuthoritativeView(view).structureAdvice?.policyVersion).toBe('TASTYCAST_STRUCTURE_ADVICE_V3_MAGAZINE_STAGING')
    render(<DecisionRail view={view} />)
    expect(screen.getByText('V3 CLOSED')).toBeInTheDocument()
    const illegal = structuredClone(view)
    illegal.structureAdvice = advice('LONG_CALL', 'EXPRESSIONS_CLOSED')
    expect(() => parseAuthoritativeView(illegal)).toThrow(/runtime contract/)
  })

  it('labels a displayed opportunity as analysis rather than an executed selection', () => {
    const view = marketOnlyTestView()
    render(<DecisionRail view={view} opportunity={{
      opportunityId: 'opportunity',
      strategyKey: 'strategy',
      candidateId: 'candidate',
      forecastAcceptanceId: 'acceptance',
      scenarioSetId: 'scenario',
      authorityLevel: 'SCENARIO_EVALUATED',
      kind: 'LONG_PUT',
      expiration: '2026-09-24',
      legs: [{ contractId: 'put', action: 'BUY', side: 'PUT', strike: 100, quantity: 1 }],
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
      rankingScore: 0.8,
      rankingPolicyVersion: 'test',
    }} />)
    expect(screen.getByText('Analyzed expression')).toBeInTheDocument()
    expect(screen.queryByText('Selected strategy')).not.toBeInTheDocument()
  })
})
