import type { PredictiveTradeView } from '../domain/view'

export interface PredictiveViewAdapter {
  load(): Promise<PredictiveTradeView>
}
