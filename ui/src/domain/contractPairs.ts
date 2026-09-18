import type {
  ContractPairView,
  ContractView,
  EvidenceAuthorityLevel,
  OptionReferencePairView,
  OptionReferenceView,
} from './view'

export function contractPairs(contracts: ContractView[], spot?: number): ContractPairView[] {
  const surfaces = new Map<string, { calls: ContractView[]; puts: ContractView[] }>()
  for (const contract of contracts.filter(modeledContract)) {
    const key = `${contract.scenarioSetId}:${contract.expiration}`
    const surface = surfaces.get(key) ?? { calls: [], puts: [] }
    if (contract.side === 'CALL') surface.calls.push(contract)
    else surface.puts.push(contract)
    surfaces.set(key, surface)
  }

  const pairs: ContractPairView[] = []
  for (const surface of surfaces.values()) {
    const calls = [...surface.calls].sort((left, right) => left.strike - right.strike)
    const puts = [...surface.puts].sort((left, right) => left.strike - right.strike)
    const putsByStrike = new Map(puts.map((put) => [put.strike, put]))
    const usedCalls = new Set<string>()
    const usedPuts = new Set<string>()

    // Same-strike comparisons have stable economic meaning across forecast
    // vintages and are the clearest default for an ATM call/put comparison.
    for (const call of calls) {
      const put = putsByStrike.get(call.strike)
      if (!put || !samePnlGrid(call, put)) continue
      pairs.push(displayPair(call, put))
      usedCalls.add(call.contractId)
      usedPuts.add(put.contractId)
    }

    // Sparse fresh surfaces can temporarily lack one side at a strike. Retain
    // the remaining authoritative contracts as nearest balanced comparisons.
    const remainingCalls = calls.filter((call) => !usedCalls.has(call.contractId))
    const remainingPuts = puts.filter((put) => !usedPuts.has(put.contractId))
    const count = Math.min(remainingCalls.length, remainingPuts.length)
    for (let index = 0; index < count; index += 1) {
      const call = remainingCalls[index]
      const put = remainingPuts[index]
      if (call && put && samePnlGrid(call, put)) pairs.push(displayPair(call, put))
    }
  }

  return pairs.sort((left, right) => {
      if (spot !== undefined && Number.isFinite(spot)) {
        const distanceDifference = pairDistance(left, spot) - pairDistance(right, spot)
        if (distanceDifference !== 0) return distanceDifference
      }
      const scoreDifference = Math.max(right.call.candidateScore, right.put.candidateScore)
        - Math.max(left.call.candidateScore, left.put.candidateScore)
      return scoreDifference || left.pairId.localeCompare(right.pairId)
    })
}

function modeledContract(contract: ContractView): boolean {
  return isScenarioEvaluatedAuthority(contract.authorityLevel) && contract.pnlForecast.length > 0
}

function displayPair(call: ContractView, put: ContractView): ContractPairView {
  return {
    pairId: `CONTRACT:${call.contractId}:${put.contractId}`,
    call,
    put,
  }
}

function samePnlGrid(call: ContractView, put: ContractView): boolean {
  return call.scenarioSetId === put.scenarioSetId
    && call.pnlForecast.length === put.pnlForecast.length
    && call.pnlForecast.every((point, index) => point.minute === put.pnlForecast[index]?.minute)
}

function pairDistance(pair: ContractPairView, spot: number): number {
  return Math.max(Math.abs(pair.call.strike - spot), Math.abs(pair.put.strike - spot))
}

export function isScenarioEvaluatedAuthority(level: EvidenceAuthorityLevel): boolean {
  return ['SCENARIO_EVALUATED', 'CALIBRATED', 'VALIDATED', 'GATE_ELIGIBLE'].includes(level)
}

/**
 * Build balanced call/put comparisons from a captured reference-only chain.
 * Calls are selected from spot upward and puts from spot downward so a scan
 * changes the pair as one unit. No option economics are inferred here.
 */
export function optionReferencePairs(
  references: OptionReferenceView[],
  spot: number,
): OptionReferencePairView[] {
  const expirations = new Map<string, OptionReferenceView[]>()
  for (const reference of references) {
    const values = expirations.get(reference.expiration) ?? []
    values.push(reference)
    expirations.set(reference.expiration, values)
  }

  const pairs: OptionReferencePairView[] = []
  for (const [expiration, values] of [...expirations.entries()].sort(([left], [right]) => left.localeCompare(right))) {
    const allCalls = uniqueByStrike(values.filter((value) => value.side === 'CALL'))
      .sort((left, right) => distanceOrder(left.strike, right.strike, spot, 'CALL'))
    const allPuts = uniqueByStrike(values.filter((value) => value.side === 'PUT'))
      .sort((left, right) => distanceOrder(left.strike, right.strike, spot, 'PUT'))
    const outwardCalls = allCalls.filter((value) => value.strike >= spot)
    const outwardPuts = allPuts.filter((value) => value.strike <= spot)
    // Prefer economically intuitive outward pairs. Fall back to the nearest
    // captured contracts only when one side of a sparse chain has no outward
    // reference at all.
    const calls = outwardCalls.length > 0 && outwardPuts.length > 0 ? outwardCalls : allCalls
    const puts = outwardCalls.length > 0 && outwardPuts.length > 0 ? outwardPuts : allPuts
    const count = Math.min(calls.length, puts.length)
    for (let index = 0; index < count; index += 1) {
      const call = calls[index]
      const put = puts[index]
      if (!call || !put) continue
      pairs.push({
        pairId: `REFERENCE:${expiration}:${call.contractId}:${put.contractId}`,
        call,
        put,
      })
    }
  }
  return pairs
}

function uniqueByStrike(references: OptionReferenceView[]): OptionReferenceView[] {
  const unique = new Map<number, OptionReferenceView>()
  for (const reference of references) {
    if (!unique.has(reference.strike)) unique.set(reference.strike, reference)
  }
  return [...unique.values()]
}

function distanceOrder(left: number, right: number, spot: number, side: 'CALL' | 'PUT'): number {
  const leftPreferred = side === 'CALL' ? left >= spot : left <= spot
  const rightPreferred = side === 'CALL' ? right >= spot : right <= spot
  if (leftPreferred !== rightPreferred) return leftPreferred ? -1 : 1
  return Math.abs(left - spot) - Math.abs(right - spot) || left - right
}
