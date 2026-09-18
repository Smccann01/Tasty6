import { describe, expect, it } from 'vitest'
import { contractPairs, optionReferencePairs } from '../src/domain/contractPairs'
import { authoritativeTestView } from './support/authoritativeView'

describe('call/put pair construction', () => {
  it('only combines scenario-evaluated contracts from the same immutable ScenarioSet', () => {
    const contracts = structuredClone(authoritativeTestView.contracts)
    const firstPair = contracts.filter((contract) => contract.comparisonPairId === contracts[0]?.comparisonPairId)
    expect(firstPair).toHaveLength(2)
    if (firstPair[1]) firstPair[1].scenarioSetId = 'different-scenario-set'

    const pairs = contractPairs(contracts)

    expect(pairs.some((pair) => pair.put.contractId === firstPair[1]?.contractId)).toBe(false)
    expect(pairs.every((pair) => pair.call.scenarioSetId === pair.put.scenarioSetId)).toBe(true)
  })

  it('scans captured chain references as balanced call/put pairs without deriving economics', () => {
    const pairs = optionReferencePairs([
      { contractId: 'C-190', side: 'CALL', strike: 190, expiration: '2026-10-16', capturedAt: '2026-09-17T14:00:00Z' },
      { contractId: 'C-195', side: 'CALL', strike: 195, expiration: '2026-10-16', capturedAt: '2026-09-17T14:00:00Z' },
      { contractId: 'P-180', side: 'PUT', strike: 180, expiration: '2026-10-16', capturedAt: '2026-09-17T14:00:00Z' },
      { contractId: 'P-175', side: 'PUT', strike: 175, expiration: '2026-10-16', capturedAt: '2026-09-17T14:00:00Z' },
    ], 185)

    expect(pairs.map((pair) => [pair.call.strike, pair.put.strike])).toEqual([[190, 180], [195, 175]])
  })

  it('retains higher authority pairs because calibration and validation include scenario evidence', () => {
    const contracts = structuredClone(authoritativeTestView.contracts)
    for (const contract of contracts) contract.authorityLevel = 'CALIBRATED'

    expect(contractPairs(contracts)).toHaveLength(2)
  })

  it('orders modeled pairs nearest to spot and uses a stable contract selection identity', () => {
    const contracts = structuredClone(authoritativeTestView.contracts)
    const pairs = contractPairs(contracts, 186)

    expect([pairs[0].call.strike, pairs[0].put.strike]).toEqual([185, 185])
    expect(pairs[0].pairId).toBe(`CONTRACT:${pairs[0].call.contractId}:${pairs[0].put.contractId}`)
  })

  it('keeps display selection stable when producer comparison lineage changes', () => {
    const first = contractPairs(structuredClone(authoritativeTestView.contracts), 186)
    const nextContracts = structuredClone(authoritativeTestView.contracts)
    for (const contract of nextContracts) contract.comparisonPairId = `next-${contract.comparisonPairId}`
    const next = contractPairs(nextContracts, 186)

    expect(next.map((pair) => pair.pairId)).toEqual(first.map((pair) => pair.pairId))
  })
})
