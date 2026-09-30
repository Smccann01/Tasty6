import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it } from 'vitest'
import { parseAuthoritativeView } from '../src/adapters/authoritativeAdapter'
import { WaveChartV2 } from '../src/components/WaveChartV2'
import type { ForecastPoint, PredictiveTradeView, WaveChartView } from '../src/domain/view'
import { authoritativeTestView } from './support/authoritativeView'

function path(minutes: number): ForecastPoint[] {
  return [
    { minute: 0, price: 185, p10: 185, p25: 185, p50: 185, p75: 185, p90: 185 },
    { minute: minutes, price: 186, p10: 183.5, p25: 184.5, p50: 186, p75: 187, p90: 188 },
  ]
}

function waveChart(): WaveChartView {
  return {
    schemaVersion: 2,
    contractVersion: 'WAVE_CHART_V2',
    authority: 'DISPLAY_ONLY_AUTHORITATIVE_EVIDENCE_NO_EXECUTION_AUTHORITY',
    symbol: 'SPY',
    currentPrice: 185,
    observedAt: '2026-09-24T15:30:00Z',
    defaultHorizonSeconds: 300,
    maximumWaveHoldSeconds: 600,
    actualHistory: [{ minute: -1, price: 184.5 }, { minute: 0, price: 185 }],
    volumeHistory: [
      { minute: -1, volume: 1200, relativeVolume: 1, volumeVelocityZ: 0 },
      { minute: 0, volume: 2400, relativeVolume: 2, volumeVelocityZ: 1.2 },
    ],
    horizons: ([60, 300, 900, 1800] as const).map((seconds) => ({
      horizonSeconds: seconds,
      role: seconds === 60 ? 'IGNITION' as const : seconds === 300 ? 'PRIMARY' as const : 'CONTEXT' as const,
      probabilityUp: 0.72,
      directionAgreement: 0.68,
      forecastPath: path(seconds / 60),
      targetLevel: seconds <= 300 ? 186.1 : null,
      adverseLevel: seconds <= 300 ? 184.5 : null,
      probabilityTargetFirst: seconds <= 300 ? 0.63 : null,
      probabilityAdverseFirst: seconds <= 300 ? 0.24 : null,
      probabilityNeither: seconds <= 300 ? 0.13 : null,
      continuationProbability: seconds <= 300 ? 0.71 : null,
    })),
    wave: {
      waveId: 'wave-test',
      state: 'EXPANSION_UP',
      direction: 'UP',
      condition: 'BREAKOUT_EXPANSION',
      waveAgeSeconds: 46,
      confidence: 0.72,
      expectedRemainingMfeBps: 54,
      expectedRemainingMaeBps: 17,
      predictedPeakSeconds: 214,
      expectedRemainingSeconds: 168,
      expectedPeakAt: '2026-09-24T15:32:48Z',
      expectedPeakMinute: 2.8,
      expectedPeakPrice: 186,
      quality: 'HIGH',
      reasonCodes: ['EXPANSION_CONFIRMED'],
    },
    oiZones: [{ side: 'CALL', lowerPrice: 186.9, upperPrice: 187.1, openInterest: 5400, expiration: '2026-09-25', label: 'CALL OI · 5400' }],
    selectedAttack: null,
  }
}

function viewWithWaveChart(): PredictiveTradeView {
  const view = structuredClone(authoritativeTestView)
  view.waveChart = waveChart()
  return view
}

describe('Wave Chart V2', () => {
  it('defaults to the 5-minute operator view and renders only observed volume', () => {
    const view = viewWithWaveChart()
    const { container } = render(<WaveChartV2 view={view} onPause={() => undefined} onResume={() => undefined} />)

    expect(screen.getByRole('button', { name: '5m' })).toHaveAttribute('aria-pressed', 'true')
    expect(screen.getAllByText('EXPANSION UP')).toHaveLength(2)
    expect(screen.getByText('63%')).toBeInTheDocument()
    expect(screen.getByText('Primary trade view')).toBeInTheDocument()
    expect(screen.getByText('Top open interest')).toBeInTheDocument()
    expect(screen.getByText('5,400')).toBeInTheDocument()
    expect(container.querySelectorAll('.wave-volume-bar')).toHaveLength(2)
    expect(container.querySelector('.wave-future-field')).toBeInTheDocument()
  })

  it('marks 15-minute analysis as context and preserves the original chart in Research', async () => {
    const user = userEvent.setup()
    const view = viewWithWaveChart()
    render(<WaveChartV2 view={view} onPause={() => undefined} onResume={() => undefined} />)

    await user.click(screen.getByRole('button', { name: '15m' }))
    expect(screen.getByText('Context only · 10m max hold')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'RESEARCH' }))
    expect(screen.getByRole('heading', { name: 'SPY Underlying Forecast' })).toBeInTheDocument()
  })

  it('fails the runtime contract when browser-facing wave evidence is malformed', () => {
    const valid = viewWithWaveChart()
    expect(parseAuthoritativeView(valid).waveChart?.defaultHorizonSeconds).toBe(300)
    const invalid = structuredClone(valid)
    if (invalid.waveChart) invalid.waveChart.maximumWaveHoldSeconds = 900 as 600
    expect(() => parseAuthoritativeView(invalid)).toThrow(/runtime contract/)
  })

  it('falls back to Research without inventing Wave data', async () => {
    const user = userEvent.setup()
    render(<WaveChartV2 view={structuredClone(authoritativeTestView)} onPause={() => undefined} onResume={() => undefined} />)
    expect(screen.getByRole('button', { name: 'OPTION' })).toHaveClass('active')
    await user.click(screen.getByRole('button', { name: 'WAVE' }))
    expect(screen.getByText('Wave Chart is standing down')).toBeInTheDocument()
  })
})
