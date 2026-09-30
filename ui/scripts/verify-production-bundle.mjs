import { readdir } from 'node:fs/promises'
import { relative, resolve, sep } from 'node:path'
import process from 'node:process'
import { URL, fileURLToPath } from 'node:url'

const uiRoot = resolve(fileURLToPath(new URL('..', import.meta.url)))
const distRoot = resolve(uiRoot, 'dist')
const entries = await readdir(distRoot, { recursive: true, withFileTypes: true })

const bundledPaths = entries
  .filter((entry) => entry.isFile())
  .map((entry) => relative(distRoot, resolve(entry.parentPath, entry.name)).split(sep).join('/'))

const forbidden = bundledPaths.filter((path) => (
  path === 'active-views.json'
  || path.startsWith('views/')
))

if (forbidden.length > 0) {
  throw new Error(`production bundle contains generated session views: ${forbidden.join(', ')}`)
}

if (!bundledPaths.includes('replay-view.json')) {
  throw new Error('production bundle is missing the tracked replay-view.json compatibility seed')
}

process.stdout.write(`production bundle verified (${bundledPaths.length} files, no generated session views)\n`)
