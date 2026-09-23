import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { App } from '../src/app/App'
import { ForecastModels } from '../src/components/ForecastModels'
import type { TastyCastView } from '../src/domain/view'
import { marketOnlyTestView } from './support/authoritativeView'

function member(model: string, status: 'ACTIVE' | 'UNAVAILABLE', probabilityUp: number | null, weight: number) {
  return {
    model,
    modelVersion: `${model}-v1`,
    status,
    reason: status === 'UNAVAILABLE' ? 'PENDING_VALIDATED_ARTIFACTS' : null,
    probabilityUp,
    expectedReturn: probabilityUp === null ? null : 0.01,
    returnSigma: probabilityUp === null ? null : 0.02,
    weight,
  }
}

function ensemble(): TastyCastView {
  const members = [
    member('PRIOR', 'ACTIVE', 0.5, 0.5),
    member('MOMENTUM', 'ACTIVE', 0.51, 0.5),
    member('GRADIENT_BOOSTED', 'UNAVAILABLE', null, 0),
  ]
  return {
    forecastId: 'forecast-1',
    symbol: 'SPY',
    decisionTimestamp: '2026-09-17T15:00:00Z',
    sourceSnapshotId: 'snapshot-1',
    sourcePriceTimestamp: '2026-09-17T15:00:00Z',
    sourcePrice: 100,
    sourceSampleCount: 300,
    sourceAgeMs: 100,
    regime: 'CHOP',
    regimeConfidence: 0.8,
    quality: 'HIGH',
    qualityReason: 'STRONG_CAUSAL_MODEL_AGREEMENT',
    ensembleVersion: 'TASTYCAST_CAUSAL_ENSEMBLE_V1',
    weightPolicyVersion: 'TASTYCAST_REGIME_WEIGHTS_V1',
    calibrationVersion: 'TASTYCAST_ADAPTIVE_CONFORMAL_V2',
    horizons: [
      {
        horizonSeconds: 60,
        probabilityUp: 0.5,
        expectedReturn: 0.001,
        expectedPrice: 100.1,
        directionAgreement: 0.8,
        forecastDispersion: 0.002,
        members,
        path: [{ minute: 1, price: 100.1, p10: 99, p25: 99.5, p50: 100.1, p75: 100.6, p90: 101 }],
      },
      {
        horizonSeconds: 300,
        probabilityUp: 0.51,
        expectedReturn: 0.002,
        expectedPrice: 100.2,
        directionAgreement: 0.8,
        forecastDispersion: 0.002,
        members: members.map((item) => item.model === 'MOMENTUM' ? { ...item, probabilityUp: 0.53 } : item),
        path: [{ minute: 5, price: 100.2, p10: 99, p25: 99.5, p50: 100.2, p75: 100.8, p90: 101.2 }],
      },
    ],
  }
}

describe('ForecastModels', () => {
  it('lists every served ensemble member and does not invent V4 controls', () => {
    const view = marketOnlyTestView()
    view.tastycast = ensemble()
    render(<ForecastModels view={view} />)

    expect(screen.getByRole('heading', { name: 'Forecast models' })).toBeInTheDocument()
    expect(screen.getByText('PRIOR')).toBeInTheDocument()
    expect(screen.getByText('MOMENTUM')).toBeInTheDocument()
    expect(screen.getByText('GRADIENT BOOSTED')).toBeInTheDocument()
    expect(screen.getByText('UNAVAILABLE')).toBeInTheDocument()
    expect(screen.getByText('53.0%')).toBeInTheDocument()
    expect(screen.getByText('V4 Forecast Center not on this snapshot')).toBeInTheDocument()
    expect(screen.getByText(/pruning not authorized/i)).toBeInTheDocument()
    expect(screen.queryByText('Forecast Center · frozen controls A0–A5')).not.toBeInTheDocument()
  })
})

afterEach(() => {
  vi.restoreAllMocks()
  window.history.replaceState({}, '', '/')
})

describe('Models workspace tab', () => {
  it('opens a dedicated window for ensemble members from Overview', async () => {
    const view = marketOnlyTestView()
    view.tastycast = ensemble()
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: true, json: async () => view } as Response)
    const user = userEvent.setup()

    render(<App />)

    expect(await screen.findByRole('tab', { name: /Models 3/ })).toBeInTheDocument()
    expect(screen.queryByRole('heading', { name: 'Forecast models' })).not.toBeInTheDocument()
    await user.click(screen.getByRole('tab', { name: /Models 3/ }))
    const panel = screen.getByRole('tabpanel', { name: /Models/ })
    expect(panel).toHaveTextContent('Forecast models')
    expect(panel).toHaveTextContent('PRIOR')
    expect(panel).toHaveTextContent('V4 Forecast Center not on this snapshot')
  })
})
