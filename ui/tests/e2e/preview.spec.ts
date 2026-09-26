import { expect, test, type Page } from '@playwright/test'
import { authoritativeConnectedSimTestView, authoritativePositionTestView, authoritativeSpreadTestView } from '../support/authoritativeView'

function authoritativeMoverViews() {
  const spy = authoritativeConnectedSimTestView()
  const amd = structuredClone(spy)
  const qqq = structuredClone(spy)
  amd.symbol = 'AMD'
  qqq.symbol = 'QQQ'
  const movers = [
    { symbol: 'AMD', direction: 'UP' as const, rank: 1, previousRank: 2, price: 185, changePercent: 1.4, modelUpProbability: 0.64, freshnessMs: 20, sparkline: [183, 184, 185] },
    { symbol: 'QQQ', direction: 'DOWN' as const, rank: 1, previousRank: 1, price: 590, changePercent: -0.8, modelUpProbability: 0.42, freshnessMs: 25, sparkline: [594, 592, 590] },
  ]
  spy.movers = movers
  amd.movers = movers
  qqq.movers = movers
  return { SPY: spy, AMD: amd, QQQ: qqq }
}

async function routeAuthoritativeMoverViews(page: Page) {
  const views = authoritativeMoverViews()
  await page.route((url) => url.pathname === '/projection-api/stream', async (route) => route.abort())
  await page.route((url) => url.pathname === '/projection-api/view', async (route) => {
    const symbol = new URL(route.request().url()).searchParams.get('symbol') ?? 'SPY'
    const view = views[symbol as keyof typeof views]
    if (!view) {
      await route.fulfill({ status: 404, body: 'authoritative projection is unavailable' })
      return
    }
    await route.fulfill({ json: view })
  })
}

test('default application opens the first modeled mover without inventing option evidence', async ({ page }, testInfo) => {
  const forbiddenRequests: string[] = []
  page.on('request', (request) => {
    const url = new URL(request.url())
    if (url.origin !== 'http://127.0.0.1:4173' || /\/api\/|broker|order/i.test(url.pathname)) {
      forbiddenRequests.push(request.url())
    }
  })

  await page.goto('/')
  await expect(page).toHaveTitle('Tasty 6 — Predictive Trading Laboratory')
  await expect(page.locator('.authority-banner')).toContainText(/REPLAY|HYBRID|LIVE|STALE/)
  await expect(page.getByRole('img', {
    name: /actual price and .* Wave forecast|market history with unvalidated underlying forecast|underlying forecast with separate call and put profitability distributions|market forecast with selected open trade performance/i,
  })).toBeVisible()
  await expect(page.getByRole('button', { name: 'WAVE', exact: true })).toBeVisible()
  await expect(page.getByText('Primary trade view')).toBeVisible()
  await expect(page.locator('.mover-card').first()).toBeEnabled()
  const moverCount = await page.locator('.mover-card').count()
  expect(moverCount).toBeGreaterThan(0)
  expect(moverCount).toBeLessThanOrEqual(20)
  await expect(page.getByText('Top 10 Gainers')).toBeVisible()
  await expect(page.getByText('Top 10 Decliners')).toBeVisible()
  await page.getByRole('button', { name: 'OPTION', exact: true }).click()
  await expect(page.getByText('One neutral underlying forecast')).toBeVisible()
  await expect(page.getByRole('img', {
    name: /underlying forecast with separate call and put profitability distributions/i,
  })).toBeVisible()
  await page.getByRole('tab', { name: /Positions/ }).click()
  await expect(page.getByRole('heading', { name: 'Open Positions' })).toBeVisible()
  await expect(page.locator('.position-source-tabs').getByRole('button', { name: /SIM \d+/ })).toBeVisible()
  await page.getByRole('tab', { name: /Research/ }).click()
  await expect(page.getByRole('heading', { name: 'Research' })).toBeVisible()
  await expect(page.getByText('NO PROMOTION AUTHORITY')).toBeVisible()
  await expect(page.getByText('UNVALIDATED · IN PROGRESS')).toBeVisible()
  await expect(page.getByText('Continuous causal SIM session · unvalidated', { exact: false })).toBeVisible()
  await expect(page.getByText('Broker write capability: NONE')).toBeVisible()
  await expect(page.getByRole('button', { name: 'LIVE LOCKED' })).toBeDisabled()
  await expect(page.locator('body')).not.toContainText('FIXTURE')
  await expect(page.locator('body')).not.toContainText('synthetic')
  await expect.poll(() => forbiddenRequests).toEqual([])
  await page.screenshot({ path: testInfo.outputPath(`tasty6-authoritative-${testInfo.project.name}.png`), fullPage: true })
})

test('header cockpit opens session instruments without broker write', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByRole('button', { name: 'Cockpit' })).toBeVisible()
  await page.getByRole('button', { name: 'Cockpit' }).click()
  await expect(page.getByRole('heading', { name: 'Cockpit' })).toBeVisible()
  await expect(page.getByText('Broker write', { exact: true })).toBeVisible()
  await expect(page.getByText('180–900s')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Apply SIM overlay' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Apply SIM overlay' })).toBeDisabled()
  await expect(page.getByLabel('Forecast-trade overlay')).toBeVisible()
  await expect(page.getByLabel('Forecast-trade overlay').getByText('Hold floor')).toBeVisible()
  await expect(page.getByText('Why no trade? · authoritative decision trace')).toBeVisible()
  await expect(page.locator('.decision-trace-table tbody tr').first()).toBeVisible()
  await expect(page.getByRole('button', { name: 'LIVE LOCKED' })).toBeDisabled()
  await page.getByRole('button', { name: 'Back to market' }).click()
  await expect(page.getByRole('img', {
    name: /actual price and .* Wave forecast|market history with unvalidated underlying forecast|underlying forecast with separate call and put profitability distributions|market forecast with selected open trade performance/i,
  })).toBeVisible()
})

test('legacy same-origin replay URL remains compatible', async ({ page }) => {
  await page.goto('/?replay=/replay-view.json')
  await expect(page.locator('.authority-banner')).toContainText(/REPLAY|HYBRID|LIVE|STALE/)
})

test('searches a universe ticker and opens its forecast without inventing one', async ({ page }) => {
  await routeAuthoritativeMoverViews(page)
  await page.goto('/')
  const search = page.getByRole('form', { name: 'Search tickers and request a forecast' })
  await expect(search).toBeVisible()
  await expect(page.locator('.market-hero h1')).toHaveText('SPY')
  await search.getByRole('textbox', { name: 'Ticker' }).fill('AMD')
  await search.getByRole('button', { name: 'Forecast', exact: true }).click()
  await expect(page.locator('.market-hero h1')).toHaveText('AMD')
  await expect(page.getByRole('img', {
    name: /AMD (actual price and .* Wave forecast|underlying forecast with separate call and put profitability distributions)/i,
  })).toBeVisible()
})

test('every published daily mover has a real same-origin detail projection', async ({ page }) => {
  await routeAuthoritativeMoverViews(page)
  const missing: string[] = []
  page.on('response', (response) => {
    if (/\/views\/[^/]+\.json/.test(new URL(response.url()).pathname) && !response.ok()) {
      missing.push(`${response.status()} ${response.url()}`)
    }
  })
  await page.goto('/')
  await expect(page.locator('.mover-card').first()).toBeVisible()
  const symbols = await page.locator('.mover-card .mover-symbol').allTextContents()
  expect(symbols.length).toBeGreaterThan(0)
  expect(await page.locator('.mover-meta').allTextContents()).not.toContainEqual(expect.stringContaining('Forecast unavailable'))
  for (const symbol of symbols) {
    await page.locator('.mover-card', { hasText: symbol }).click()
    await expect(page.locator('.market-hero h1')).toHaveText(symbol)
    await expect(page.getByRole('img', {
      name: /actual price and .* Wave forecast|market history with unvalidated underlying forecast|underlying forecast with separate call and put profitability distributions|market forecast with selected open trade performance/i,
    })).toBeVisible()
    await expect(page.getByText('PREDICTION UNAVAILABLE')).toHaveCount(0)
    await expect(page.locator('.authority-banner')).toContainText(/REPLAY|HYBRID|LIVE|STALE/)
  }
  expect(missing).toEqual([])
})

test('inactive context requests fail closed and return to the connected producer', async ({ page }) => {
  await page.goto('/')

  await expect(page.getByLabel('Market hours')).toHaveValue(/NORMAL|EXTENDED/)
  const activeMarketHours = await page.getByLabel('Market hours').inputValue()
  await expect(page.getByLabel('Execution mode')).toHaveValue('SIM')
  await expect(page.getByLabel('Broker environment')).toHaveValue('PROD')
  await expect(page.locator('.connection-state strong')).toContainText(/REPLAY READY|CONNECTED|RECONNECTING|DISCONNECTED/)
  await expect(page.getByText('latency n/a')).toBeVisible()

  await page.getByLabel('Market hours').selectOption('EXTENDED')
  await page.getByLabel('Execution mode').selectOption('LIVE')
  await page.getByLabel('Broker environment').selectOption('CERT')

  await expect(page.getByLabel('Market hours')).toHaveValue(activeMarketHours)
  await expect(page.getByLabel('Execution mode')).toHaveValue('SIM')
  await expect(page.getByLabel('Broker environment')).toHaveValue('PROD')
  await expect(page.locator('.connection-state strong')).toContainText(/REPLAY READY|CONNECTED|RECONNECTING|DISCONNECTED/)
  await expect(page.getByRole('button', { name: 'LIVE LOCKED' })).toBeDisabled()
})

test('authoritative option projection renders one market forecast and both profitability paths', async ({ page }, testInfo) => {
  await page.route((url) => url.pathname === '/replay-view.json', async (route) => {
    await route.fulfill({ json: authoritativeConnectedSimTestView() })
  })
  await page.goto('/?replay=/replay-view.json')

  await expect(page.getByText('CONNECTED', { exact: true })).toBeVisible()
  await expect(page.getByText('12 ms', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'OPTION', exact: true }).click()
  await expect(page.getByText('One neutral underlying forecast')).toBeVisible()
  await expect(page.getByRole('img', {
    name: /underlying forecast with separate call and put profitability distributions/i,
  })).toBeVisible()
  await expect(page.getByText('independent alternatives · not a combined order')).toBeVisible()
  await page.getByRole('tab', { name: /Pairs/ }).click()
  await expect(page.getByText('Pair Intelligence')).toBeVisible()
  await page.screenshot({ path: testInfo.outputPath(`tasty6-dual-path-${testInfo.project.name}.png`), fullPage: true })
})

test('authoritative spread evidence renders the two-leg Spread Lab without creating an order', async ({ page }, testInfo) => {
  await page.route((url) => url.pathname === '/replay-view.json', async (route) => {
    await route.fulfill({ json: authoritativeSpreadTestView() })
  })
  await page.goto('/?replay=/replay-view.json')

  await page.getByRole('tab', { name: /Spreads/ }).click()
  await expect(page.getByRole('heading', { name: 'Defined-Risk Spread Lab' })).toBeVisible()
  await expect(page.getByText('Distribution evidence · not an order')).toBeVisible()
  await expect(page.getByText('Probability mass by payoff zone')).toBeVisible()
  await expect(page.getByText('BEST BALANCED', { exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'LIVE LOCKED' })).toBeDisabled()
  await page.screenshot({ path: testInfo.outputPath(`tasty6-spread-lab-${testInfo.project.name}.png`), fullPage: true })
})

test('selected open trade matures on the predictive chart with directional event evidence', async ({ page }, testInfo) => {
  await page.route((url) => url.pathname === '/replay-view.json', async (route) => {
    await route.fulfill({ json: authoritativePositionTestView() })
  })
  await page.goto('/?replay=/replay-view.json')

  await expect(page.getByRole('region', { name: 'Selected open trade maturity' })).toBeVisible()
  await expect(page.getByText('Directional edge')).toBeVisible()
  await expect(page.getByRole('region', { name: 'Selected open trade maturity' }).getByText('53.8%')).toBeVisible()
  await expect(page.getByText(/Target first 53.8% · stop first 17.3%/)).toBeVisible()
  await expect(page.getByRole('img', { name: /selected open trade performance and exit thresholds/i })).toBeVisible()
  await expect(page.getByText('TARGET +30%')).toBeVisible()
  await expect(page.getByText('STOP -20%')).toBeVisible()
  await expect(page.getByText('BUY 185.0C')).toBeVisible()
  await expect(page.getByText('SELL 190.0C')).toBeVisible()
  await expect(page.getByRole('button', { name: 'LIVE LOCKED' })).toBeDisabled()
  await page.screenshot({ path: testInfo.outputPath(`tasty6-position-maturity-${testInfo.project.name}.png`), fullPage: true })
})

test('trading palette switches between persistent dark and light themes', async ({ page }, testInfo) => {
  await page.goto('/')
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')

  await page.getByRole('button', { name: 'Switch to light mode' }).click()
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light')
  await expect(page.getByRole('button', { name: 'Switch to dark mode' })).toBeVisible()
  await expect.poll(() => page.evaluate(() => localStorage.getItem('tasty6-theme'))).toBe('light')

  await page.reload()
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light')
  await page.screenshot({ path: testInfo.outputPath(`tasty6-light-${testInfo.project.name}.png`), fullPage: true })
})
