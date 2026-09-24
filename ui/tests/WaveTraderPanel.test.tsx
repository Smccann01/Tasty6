import { render, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { WaveTraderPanel } from '../src/components/WaveTraderPanel'
import type { WaveTraderView } from '../src/domain/view'

const authority = 'SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY' as const

function evaluation(): WaveTraderView {
  return {
    action: {
      symbol: 'AMD', observed_at: '2026-09-23T15:00:00Z', score: 91, state: 'SURGING',
      direction_bias: 'UP', liquidity_score: 88, reason_codes: ['OPTION_ACTIVITY_ABNORMAL'], authority,
    },
    wave: {
      wave_id: 'wave-1', symbol: 'AMD', observed_at: '2026-09-23T15:00:00Z', state: 'IGNITION_UP',
      direction: 'UP', condition: 'IGNITION', reason_codes: ['IGNITION_CONFIRMED'], authority,
    },
    forecast: {
      wave_id: 'wave-1', forecast_at: '2026-09-23T15:00:00Z', wave_age_seconds: 15,
      continuation: [{ horizon_seconds: 30, probability: 0.72 }],
      exhaustion: [{ horizon_seconds: 30, probability: 0.18 }],
      reversal: [{ horizon_seconds: 30, probability: 0.1 }],
      expected_remaining_mfe_bps: 21, expected_remaining_mae_bps: 8,
      predicted_peak_seconds: 90, expected_remaining_seconds: 120,
      quality: 'HIGH', confidence: 0.81, authority,
    },
    attack: { disposition: 'SIM_ELIGIBLE', reason_codes: ['AFTER_COST_EDGE_POSITIVE'], authority },
    authority,
  }
}

describe('WaveTraderPanel', () => {
  it('renders operating evidence while making the no-broker boundary explicit', () => {
    render(<WaveTraderPanel evaluation={evaluation()} />)
    expect(screen.getByText('91')).toBeInTheDocument()
    expect(screen.getByText('Continue')).toBeInTheDocument()
    expect(screen.getByText('72%')).toBeInTheDocument()
    expect(screen.getByText(/NO BROKER-WRITE AUTHORITY/)).toBeInTheDocument()
  })

  it('fails visibly to awaiting evidence when the sidecar is absent', () => {
    render(<WaveTraderPanel />)
    expect(screen.getByRole('heading', { name: /awaiting causal evidence/i })).toBeInTheDocument()
  })
})
