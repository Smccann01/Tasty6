import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'
import { ForecastProposalDialog } from '../src/components/ForecastProposalDialog'
import type { StrategyOpportunityView } from '../src/domain/view'
import { authoritativeTestView, controlPlaneTestView } from './support/authoritativeView'

function opportunity(): StrategyOpportunityView {
  return {
    opportunityId: 'opp-1',
    strategyKey: 'BULL_PUT_CREDIT:2026-10-16:x',
    candidateId: 'candidate-credit-1',
    forecastAcceptanceId: authoritativeTestView.forecastAcceptance?.acceptanceId,
    scenarioSetId: 'test-scenario-set-id',
    authorityLevel: 'SCENARIO_EVALUATED',
    kind: 'BULL_PUT_CREDIT',
    expiration: '2026-10-16',
    legs: [
      { contractId: 'P-180', action: 'SELL', side: 'PUT', strike: 180, quantity: 1 },
      { contractId: 'P-175', action: 'BUY', side: 'PUT', strike: 175, quantity: 1 },
    ],
    modeledProbabilityProfit: 0.72,
    calibratedProbabilityProfit: 0.68,
    probabilityTarget: 0.41,
    probabilityStop: 0.19,
    expectedPnl: 42,
    expectedReturnOnRisk: 0.18,
    expectedShortfall05: -80,
    maxLoss: 250,
    maxProfit: 120,
    liquidityScore: 80,
    fillUncertainty: 12,
    rankingLabels: ['HIGHEST_POP'],
    rankingScore: 0.81,
    rankingPolicyVersion: 'test',
    forecastFit: 'MATCH',
  }
}

describe('ForecastProposalDialog', () => {
  it('shows published forecast percentages and keeps Approve closed without a reason', async () => {
    const view = structuredClone(authoritativeTestView)
    view.controlPlane = controlPlaneTestView()
    view.controlPlane.operator.supportedCommands.push('SUBMIT_SIM_CANDIDATE')
    view.strategyOpportunities = [opportunity()]
    view.structureAdvice = {
      schemaVersion: 1,
      policyVersion: 'TASTYCAST_STRUCTURE_ADVICE_V1',
      authority: 'SHADOW_STRUCTURE_ADVICE_NO_EXECUTION_AUTHORITY',
      forecastId: 'test-prediction',
      horizonSeconds: 900,
      archetype: 'MODERATE_BULLISH',
      advisedKind: 'BULL_PUT_CREDIT',
      alternateKind: 'BULL_CALL_DEBIT',
      gate: 'EXPRESSIONS_OPEN',
      reasonCodes: ['STRUCTURE_DEFINED_RISK_CREDIT_FIRST'],
      servedEvidence: { probabilityUp: 0.6, directionEdge: 0.2, upsideTouch: null, downsideTouch: null, regime: 'TREND_UP' },
      v4Notes: [],
    }
    render(<ForecastProposalDialog symbol="SPY" view={view} status={null} onClose={() => undefined} />)
    expect(screen.getByRole('dialog', { name: 'SPY' })).toBeInTheDocument()
    expect(screen.getByText('60.0%')).toBeInTheDocument()
    expect(screen.getByText('68.0%')).toBeInTheDocument()
    expect(screen.getByText('41.0%')).toBeInTheDocument()
    expect(screen.getByText('18.0%')).toBeInTheDocument()
    const approve = screen.getByRole('button', { name: 'Approve SIM' })
    expect(approve).toBeDisabled()
    await userEvent.type(screen.getByPlaceholderText('Required to approve a SIM trade'), 'take the published credit')
    expect(approve).toBeEnabled()
  })

  it('does not offer Approve when the forecast abstained', () => {
    const view = structuredClone(authoritativeTestView)
    view.controlPlane = controlPlaneTestView()
    view.controlPlane.operator.supportedCommands.push('SUBMIT_SIM_CANDIDATE')
    view.forecastAcceptance = {
      ...view.forecastAcceptance!,
      disposition: 'ABSTAIN',
      reasonCodes: ['FORECAST_QUALITY_BELOW_ACCEPTABLE'],
    }
    view.strategyOpportunities = [opportunity()]
    render(<ForecastProposalDialog symbol="SPY" view={view} status={null} onClose={() => undefined} />)
    expect(screen.getByText(/Forecast abstained/)).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Approve SIM' })).toBeDisabled()
  })

  it('fail-closes when the session has not published that symbol', () => {
    render(
      <ForecastProposalDialog
        symbol="AMD"
        view={authoritativeTestView}
        status="No published forecast for AMD in this session"
        onClose={() => undefined}
      />,
    )
    expect(screen.getByText('No published forecast for AMD')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Approve SIM' })).toBeDisabled()
  })

  it('queues SUBMIT_SIM_CANDIDATE with the selected candidate', async () => {
    const view = structuredClone(authoritativeTestView)
    view.controlPlane = controlPlaneTestView()
    view.controlPlane.operator.supportedCommands.push('SUBMIT_SIM_CANDIDATE')
    view.strategyOpportunities = [opportunity()]
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      text: async () => JSON.stringify({ status: 'QUEUED' }),
    } as Response)
    render(<ForecastProposalDialog symbol="SPY" view={view} status={null} onClose={() => undefined} />)
    await userEvent.type(screen.getByPlaceholderText('Required to approve a SIM trade'), 'take the published credit')
    await userEvent.click(screen.getByRole('button', { name: 'Approve SIM' }))
    const body = JSON.parse(String(fetchSpy.mock.calls[0][1]?.body))
    expect(body).toMatchObject({
      command: 'SUBMIT_SIM_CANDIDATE',
      targetId: 'candidate-credit-1',
      payload: { symbol: 'SPY' },
    })
    fetchSpy.mockRestore()
  })
})
