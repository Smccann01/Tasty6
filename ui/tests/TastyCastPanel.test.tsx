import { render, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { TastyCastPanel } from '../src/components/TastyCastPanel'
import type { TastyCastView } from '../src/domain/view'

function forecast(status: 'WARMING' | 'ACTIVE'): TastyCastView {
  return {
    forecastId: 'forecast-1',
    symbol: 'AMD',
    decisionTimestamp: '2026-09-17T15:00:00Z',
    sourceSnapshotId: 'snapshot-1',
    sourcePriceTimestamp: '2026-09-17T15:00:00Z',
    sourcePrice: 100,
    sourceSampleCount: 300,
    sourceAgeMs: 100,
    regime: 'TREND_UP',
    regimeConfidence: 0.8,
    quality: 'HIGH',
    qualityReason: 'STRONG_CAUSAL_MODEL_AGREEMENT',
    ensembleVersion: 'TASTYCAST_CAUSAL_ENSEMBLE_V1',
    weightPolicyVersion: 'TASTYCAST_REGIME_WEIGHTS_V1',
    calibrationVersion: 'TASTYCAST_ADAPTIVE_CONFORMAL_V2',
    calibrationSnapshotId: 'a'.repeat(64),
    strikeMap: [{
      strike: 102,
      side: 'UPSIDE',
      normalizedDistance: 1,
      probabilities: [{ horizonSeconds: 300, probabilityTouch: 0.43, probabilityTerminalCross: 0.24 }],
      touchTimeP25Seconds: 90,
      touchTimeP50Seconds: 180,
      touchTimeP75Seconds: 240,
      authority: 'ANALYTICAL_BASELINE_UNCALIBRATED',
      modelVersion: 'TASTYCAST_BARRIER_ANALYTICAL_V1',
    }],
    horizons: [{
      horizonSeconds: 300,
      probabilityUp: 0.7,
      expectedReturn: 0.01,
      expectedPrice: 101,
      directionAgreement: 0.8,
      forecastDispersion: 0.002,
      members: [],
      path: [{ minute: 5, price: 101, p10: 99, p25: 100, p50: 101, p75: 102, p90: 103 }],
      calibration: {
        version: 'TASTYCAST_ADAPTIVE_CONFORMAL_V2',
        status,
        sampleSize: status === 'ACTIVE' ? 42 : 12,
        minimumSamples: 30,
        trailingRaw80Coverage: 0.74,
        trailingServed80Coverage: 0.79,
        trailingRaw50Coverage: 0.45,
        trailingServed50Coverage: 0.5,
        calibrated80HalfWidth: status === 'ACTIVE' ? 0.02 : null,
        calibrated50HalfWidth: status === 'ACTIVE' ? 0.01 : null,
      },
    }],
  }
}

describe('TastyCastPanel conformal evidence', () => {
  it('shows active calibrated interval coverage', () => {
    render(<TastyCastPanel forecast={forecast('ACTIVE')} />)
    expect(screen.getByText('80% calibrated range')).toBeInTheDocument()
    expect(screen.getByText('Coverage 79.0% · N 42')).toBeInTheDocument()
  })

  it('does not call a warming interval calibrated', () => {
    render(<TastyCastPanel forecast={forecast('WARMING')} />)
    expect(screen.getByText('80% model range')).toBeInTheDocument()
    expect(screen.getByText('Conformal warming 12/30')).toBeInTheDocument()
  })

  it('shows strike touch probability separately from option POP', () => {
    render(<TastyCastPanel forecast={forecast('ACTIVE')} />)
    expect(screen.getByText('Strike crossing map')).toBeInTheDocument()
    expect(screen.getByText('43.0%')).toBeInTheDocument()
    expect(screen.getByText(/analytical baseline, not option POP/i)).toBeInTheDocument()
  })
})
