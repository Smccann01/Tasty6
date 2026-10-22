import { describe, expect, it } from 'vitest'
import { parseAuthoritativeView } from '../src/adapters/authoritativeAdapter'
import { marketOnlyTestView } from './support/authoritativeView'

function invertedChallenger() {
  return {
    authority: 'SHADOW_ONLY_UNCALIBRATED' as const,
    modelVersion: 'TASTYCAST_EMPIRICAL_DISCRETE_HAZARD_V1',
    episodeCount: 1000,
    touchTimeP25Seconds: 30,
    touchTimeP50Seconds: 60,
    touchTimeP75Seconds: 90,
    probabilities: [
      { horizonSeconds: 30, probabilityTouch: 0.13, probabilityTerminalCross: 0.20 },
      { horizonSeconds: 60, probabilityTouch: 0.18, probabilityTerminalCross: 0.31 },
    ],
  }
}

describe('parseAuthoritativeView shadow challenger', () => {
  it('keeps the cockpit open by folding copied terminal-cross under empirical touch', () => {
    const view = marketOnlyTestView()
    view.tastycast = {
      forecastId: 'forecast-1',
      symbol: 'SPY',
      decisionTimestamp: '2026-09-17T15:00:00Z',
      sourceSnapshotId: 'snapshot-1',
      sourcePriceTimestamp: '2026-09-17T15:00:00Z',
      sourcePrice: 100,
      sourceSampleCount: 300,
      sourceAgeMs: 100,
      regime: 'HIGH_VOLATILITY',
      regimeConfidence: 0.5,
      quality: 'MEDIUM',
      qualityReason: 'ADEQUATE_CAUSAL_MODEL_AGREEMENT',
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
          members: [
            {
              model: 'PRIOR',
              modelVersion: 'TASTYCAST_PRIOR_V1',
              status: 'ACTIVE',
              reason: null,
              probabilityUp: 0.5,
              expectedReturn: 0,
              returnSigma: 0.02,
              weight: 1,
            },
          ],
          path: [{ minute: 1, price: 100.1, p10: 99, p25: 99.5, p50: 100.1, p75: 100.6, p90: 101 }],
        },
      ],
      barrierSurface: {
        version: 'TASTYCAST_BARRIER_ANALYTICAL_V1',
        authority: 'ANALYTICAL_BASELINE_UNCALIBRATED',
        referenceHorizonSeconds: 300,
        referenceVolatility: 0.02,
        barriers: [
          {
            side: 'DOWNSIDE',
            price: 99,
            normalizedDistance: 0.5,
            probabilities: [
              { horizonSeconds: 30, probabilityTouch: 0.4, probabilityTerminalCross: 0.2 },
              { horizonSeconds: 60, probabilityTouch: 0.5, probabilityTerminalCross: 0.3 },
            ],
            touchTimeP25Seconds: 20,
            touchTimeP50Seconds: 40,
            touchTimeP75Seconds: 80,
            challenger: invertedChallenger(),
          },
        ],
      },
    }

    const parsed = parseAuthoritativeView(view)
    const challenger = parsed.tastycast?.barrierSurface?.barriers[0]?.challenger
    expect(challenger).toBeDefined()
    expect(challenger?.probabilities[0]).toEqual({
      horizonSeconds: 30,
      probabilityTouch: 0.13,
      probabilityTerminalCross: 0.13,
    })
    expect(challenger?.probabilities[1]).toEqual({
      horizonSeconds: 60,
      probabilityTouch: 0.18,
      probabilityTerminalCross: 0.18,
    })
  })
})
