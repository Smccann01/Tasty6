import type { ScanMode } from '../domain/view'

interface PairIdentity {
  pairId: string
}

export interface ScanState {
  mode: ScanMode
  selectedPairId: string
  resumeMode: ScanMode
}

export type ScanEvent =
  | { type: 'TICK' }
  | { type: 'SELECT'; pairId: string }
  | { type: 'LOCK' }
  | { type: 'PAUSE' }
  | { type: 'RESUME' }
  | { type: 'AUTO' }
  | { type: 'STALE' }

export function initialScanState(pairs: readonly PairIdentity[]): ScanState {
  const first = pairs[0]
  if (!first) return { mode: 'PAUSED', selectedPairId: '', resumeMode: 'PAUSED' }
  return { mode: 'LOCKED', selectedPairId: first.pairId, resumeMode: 'LOCKED' }
}

export function reduceScan(
  state: ScanState,
  event: ScanEvent,
  pairs: readonly PairIdentity[],
): ScanState {
  if (event.type === 'SELECT') {
    return pairs.some((pair) => pair.pairId === event.pairId)
      ? { mode: 'LOCKED', selectedPairId: event.pairId, resumeMode: 'LOCKED' }
      : state
  }
  if (event.type === 'LOCK') {
    return { ...state, mode: 'LOCKED', resumeMode: 'LOCKED' }
  }
  if (event.type === 'PAUSE' && state.mode !== 'PAUSED') {
    return { ...state, mode: 'PAUSED', resumeMode: state.mode }
  }
  if (event.type === 'RESUME' && state.mode === 'PAUSED') {
    return { ...state, mode: state.resumeMode }
  }
  if (event.type === 'STALE') return { ...state, mode: 'PAUSED', resumeMode: 'PAUSED' }
  if (event.type === 'AUTO') return { ...state, mode: 'AUTO', resumeMode: 'AUTO' }
  if (event.type !== 'TICK' || state.mode !== 'AUTO') return state

  const index = pairs.findIndex((pair) => pair.pairId === state.selectedPairId)
  const next = pairs[(index + 1 + pairs.length) % pairs.length]
  return next ? { ...state, selectedPairId: next.pairId } : state
}
