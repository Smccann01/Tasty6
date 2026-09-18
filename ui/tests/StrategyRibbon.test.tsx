import { fireEvent, render, screen } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'
import { StrategyRibbon } from '../src/components/StrategyRibbon'
import type { StrategyOpportunityView } from '../src/domain/view'

const opportunity: StrategyOpportunityView = {
  opportunityId: 'scenario:long-call',
  strategyKey: 'LONG_CALL:2026-09-18:SPY-C763',
  candidateId: 'candidate-call',
  forecastAcceptanceId: 'forecast-acceptance-test',
  scenarioSetId: 'scenario-set-authoritative',
  authorityLevel: 'SCENARIO_EVALUATED',
  kind: 'LONG_CALL',
  expiration: '2026-09-18',
  legs: [{ contractId: 'SPY-C763', action: 'BUY', side: 'CALL', strike: 763, quantity: 1 }],
  modeledProbabilityProfit: 0.625,
  calibratedProbabilityProfit: null,
  probabilityTarget: 0.4,
  probabilityStop: null,
  expectedPnl: 24.5,
  expectedReturnOnRisk: 0.18,
  expectedShortfall05: null,
  maxLoss: 136,
  maxProfit: null,
  liquidityScore: 92,
  fillUncertainty: 10,
  rankingLabels: ['BEST_BALANCED', 'HIGHEST_POP', 'HIGHEST_EXPECTED_VALUE', 'BEST_RISK_EFFICIENCY'],
  rankingScore: 0.88,
  rankingPolicyVersion: 'strategy_opportunity_balanced_v1',
}

describe('StrategyRibbon', () => {
  it('labels uncalibrated modeled probabilities and preserves strategy families', () => {
    render(<StrategyRibbon opportunities={[opportunity]} selectedStrategyKey={opportunity.strategyKey} onSelect={() => undefined} />)
    expect(screen.getByText('Modeled POP')).toBeInTheDocument()
    expect(screen.getByText('UNCALIBRATED')).toBeInTheDocument()
    expect(screen.getByText('Best Long call · balanced')).toBeInTheDocument()
    expect(screen.getByText('Bear call credit')).toBeInTheDocument()
  })

  it('selects the authoritative opportunity without creating an order', () => {
    const onSelect = vi.fn()
    render(<StrategyRibbon opportunities={[opportunity]} selectedStrategyKey={null} onSelect={onSelect} />)
    fireEvent.click(screen.getByRole('button', { name: /best long call · balanced/i }))
    expect(onSelect).toHaveBeenCalledWith(opportunity)
  })

  it('fails closed when strategy evidence is absent', () => {
    render(<StrategyRibbon opportunities={[]} selectedStrategyKey={null} onSelect={() => undefined} />)
    expect(screen.getByText('No authoritative forecast expression yet')).toBeInTheDocument()
    expect(screen.queryByText(/modeled pop/i)).not.toBeInTheDocument()
  })
})
