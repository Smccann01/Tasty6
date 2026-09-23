import { render, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { ForecastAcceptanceBar } from '../src/components/ForecastAcceptanceBar'
import type { ForecastAcceptanceView } from '../src/domain/view'

const acceptance: ForecastAcceptanceView = {
  acceptanceId: 'acceptance-1',
  forecastId: 'forecast-1',
  horizonSeconds: 300,
  policyVersion: 'TASTYCAST_FORECAST_ACCEPTANCE_V1',
  disposition: 'ABSTAIN',
  archetype: 'NEUTRAL',
  overallScore: 0.52,
  minimumScore: 0.6,
  components: {
    directionEdge: 0.046,
    calibration: 0.5,
    modelConsensus: 0.047,
    regimeConfidence: 0.67,
    dataQuality: 0.98,
  },
  reasonCodes: ['DIRECTION_EDGE_BELOW_10_PERCENT', 'OVERALL_SCORE_BELOW_60_PERCENT'],
}

describe('ForecastAcceptanceBar', () => {
  it('makes an abstention explicit before strategy search', () => {
    render(<ForecastAcceptanceBar acceptance={acceptance} />)
    expect(screen.getByText('Abstain · no new strategy')).toBeInTheDocument()
    expect(screen.getByText('Direction Edge Below 10 Percent')).toBeInTheDocument()
    expect(screen.getByText('Overall Score Below 60 Percent')).toBeInTheDocument()
    expect(screen.getByText('52% / 60% required', { exact: false })).toBeInTheDocument()
  })

  it('does not imply acceptance when the authoritative gate is missing', () => {
    render(<ForecastAcceptanceBar />)
    expect(screen.getByText('Not published')).toBeInTheDocument()
    expect(screen.getByText(/No strategy search is authorized/)).toBeInTheDocument()
  })
})
