import { describe, expect, it } from 'vitest'
import { contractPairs } from '../src/domain/contractPairs'
import { authoritativeTestView } from './support/authoritativeView'
import { initialScanState, reduceScan } from '../src/state/scanMachine'

describe('call/put pair scan state machine', () => {
  const pairs = contractPairs(authoritativeTestView.contracts)

  it('cycles deterministic comparison pairs while keeping both sides together', () => {
    let state = initialScanState(pairs)
    expect(state.selectedPairId).toBe(pairs[0].pairId)
    expect(state.mode).toBe('LOCKED')
    state = reduceScan(state, { type: 'AUTO' }, pairs)
    state = reduceScan(state, { type: 'TICK' }, pairs)
    expect(state.selectedPairId).toBe(pairs[1].pairId)
    state = reduceScan(state, { type: 'TICK' }, pairs)
    expect(state.selectedPairId).toBe(pairs[0].pairId)
  })

  it('locks a manually selected pair and ignores timer ticks', () => {
    const target = pairs[1]
    let state = reduceScan(initialScanState(pairs), { type: 'SELECT', pairId: target.pairId }, pairs)
    expect(state.mode).toBe('LOCKED')
    state = reduceScan(state, { type: 'TICK' }, pairs)
    expect(state.selectedPairId).toBe(target.pairId)
  })

  it('uses pause as a temporary state and stale as a closed state', () => {
    const initial = initialScanState(pairs)
    const paused = reduceScan(initial, { type: 'PAUSE' }, pairs)
    expect(paused.mode).toBe('PAUSED')
    expect(reduceScan(paused, { type: 'RESUME' }, pairs).mode).toBe('LOCKED')
    const stale = reduceScan(initial, { type: 'STALE' }, pairs)
    expect(reduceScan(stale, { type: 'RESUME' }, pairs).mode).toBe('PAUSED')
  })
})
