import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const scriptDir = dirname(fileURLToPath(import.meta.url))
const webDir = resolve(scriptDir, '..')
const repo = resolve(webDir, '..')
const COVER = process.env.YORU_COVER ? resolve(process.env.YORU_COVER) : ''
if (!COVER) {
  console.error('set YORU_COVER to the folder the checks recorded into')
  process.exit(2)
}
const out = []
const say = (line = '') => out.push(line)

if (process.argv.includes('--unit')) {
  const unit = join(COVER, 'unit')
  rmSync(unit, { recursive: true, force: true })
  mkdirSync(unit, { recursive: true })
  console.log('running the Go unit tests with coverage…')
  try {
    execFileSync('go', ['test', '-cover', '-covermode=atomic', '-coverpkg=yoru/...', './...', '-args', `-test.gocoverdir=${unit}`], { cwd: repo, stdio: 'ignore' })
  } catch {
    console.log('some Go tests failed; their coverage still counts')
  }
}

function goReport() {
  const inputs = ['go', 'unit'].map((d) => join(COVER, d)).filter((d) => existsSync(d) && readdirSync(d).some((f) => f.startsWith('covmeta')))
  if (!inputs.length) return say('Go: nothing recorded')
  const text = join(COVER, 'go.txt')
  execFileSync('go', ['tool', 'covdata', 'textfmt', `-i=${inputs.join(',')}`, `-o=${text}`], { cwd: repo })
  const blocks = new Map()
  for (const line of readFileSync(text, 'utf8').split('\n')) {
    const m = /^(.+:\d+\.\d+,\d+\.\d+) (\d+) (\d+)$/.exec(line.trim())
    if (!m) continue
    const was = blocks.get(m[1])
    blocks.set(m[1], { stmts: Number(m[2]), hit: (was?.hit ?? false) || Number(m[3]) > 0 })
  }
  const merged = join(COVER, 'go-merged.txt')
  writeFileSync(merged, `mode: set\n${[...blocks].map(([k, b]) => `${k} ${b.stmts} ${b.hit ? 1 : 0}`).join('\n')}\n`)

  const packages = new Map()
  for (const [key, b] of blocks) {
    const pkg = key.slice(0, key.lastIndexOf('/'))
    const p = packages.get(pkg) ?? { stmts: 0, hit: 0 }
    p.stmts += b.stmts
    if (b.hit) p.hit += b.stmts
    packages.set(pkg, p)
  }
  say(`## Go (${inputs.map((d) => relative(COVER, d)).join(' + ')})`)
  say()
  say('| package | statements run |')
  say('|---|---|')
  for (const [pkg, p] of [...packages].sort((a, b) => a[1].hit / a[1].stmts - b[1].hit / b[1].stmts)) {
    say(`| ${pkg.replace(/^yoru\//, '')} | ${((p.hit / p.stmts) * 100).toFixed(1)}% of ${p.stmts} |`)
  }
  const funcs = execFileSync('go', ['tool', 'cover', `-func=${merged}`], { cwd: repo, encoding: 'utf8', maxBuffer: 64 << 20 })
  const never = new Map()
  for (const line of funcs.split('\n')) {
    const m = /^yoru\/(.+?):(\d+):\s+(\S+)\s+0\.0%$/.exec(line.trim())
    if (!m || m[1].startsWith('internal/bt/')) continue
    const list = never.get(m[1]) ?? []
    list.push(`${m[3]}:${m[2]}`)
    never.set(m[1], list)
  }
  say()
  say(`### Go functions no test runs (${[...never.values()].reduce((n, l) => n + l.length, 0)}, BitTorrent engine left out)`)
  say()
  for (const [file, list] of [...never].sort()) say(`- ${file}: ${list.join(', ')}`)
}

function decodeMappings(mappings) {
  const table = {}
  'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'.split('').forEach((c, i) => (table[c] = i))
  const lines = []
  let src = 0
  let line = 0
  let col = 0
  for (const text of mappings.split(';')) {
    const segments = []
    let gen = 0
    for (const seg of text.split(',')) {
      if (!seg) continue
      const fields = []
      let value = 0
      let shift = 0
      for (const c of seg) {
        const digit = table[c]
        value += (digit & 31) << shift
        if (digit & 32) shift += 5
        else {
          fields.push(value & 1 ? -(value >>> 1) : value >>> 1)
          value = 0
          shift = 0
        }
      }
      gen += fields[0]
      if (fields.length >= 4) {
        src += fields[1]
        line += fields[2]
        col += fields[3]
        segments.push([gen, src, line])
      }
    }
    lines.push(segments)
  }
  return lines
}

function webReport() {
  const webCover = join(COVER, 'web')
  if (!existsSync(webCover)) return say('Web: nothing recorded')
  const runs = readdirSync(webCover).filter((f) => f.endsWith('.json'))
  const ran = new Map()
  for (const f of runs) {
    for (const { name, functions } of JSON.parse(readFileSync(join(webCover, f), 'utf8'))) {
      const file = join(webCover, 'scripts', name)
      if (!existsSync(file)) continue
      let state = ran.get(name)
      if (!state) {
        const source = readFileSync(file, 'utf8')
        state = { source, hit: new Uint8Array(source.length) }
        ran.set(name, state)
      }
      const run = new Uint8Array(state.source.length)
      const ranges = functions.flatMap((fn) => fn.ranges).sort((a, b) => a.startOffset - b.startOffset || b.endOffset - a.endOffset)
      for (const r of ranges) run.fill(r.count > 0 ? 1 : 2, r.startOffset, r.endOffset)
      for (let i = 0; i < run.length; i++) if (run[i] === 1) state.hit[i] = 1
    }
  }
  const files = new Map()
  for (const [name, { source, hit }] of ran) {
    const mapFile = join(webCover, 'scripts', `${name}.map`)
    if (!existsSync(mapFile)) continue
    const map = JSON.parse(readFileSync(mapFile, 'utf8'))
    const starts = [0]
    for (let i = 0; i < source.length; i++) if (source.charCodeAt(i) === 10) starts.push(i + 1)
    decodeMappings(map.mappings).forEach((segments, genLine) => {
      for (const [genCol, src, origLine] of segments) {
        const path = relative(webDir, resolve(webDir, 'dist', 'assets', map.sources[src])).replaceAll('\\', '/')
        if (!path.startsWith('src/')) continue
        const lines = files.get(path) ?? new Map()
        const at = starts[genLine] + genCol
        lines.set(origLine + 1, (lines.get(origLine + 1) ?? false) || hit[at] === 1)
        files.set(path, lines)
      }
    })
  }
  const all = []
  const walk = (d) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      const p = join(d, e.name)
      if (e.isDirectory()) walk(p)
      else if (/\.(ts|tsx)$/.test(e.name) && !e.name.endsWith('.d.ts')) all.push(relative(webDir, p).replaceAll('\\', '/'))
    }
  }
  walk(join(webDir, 'src'))
  const rows = all.map((path) => {
    const lines = files.get(path)
    if (!lines) return { path, code: 0, run: 0, missed: 'never loaded' }
    const missed = [...lines].filter(([, h]) => !h).map(([n]) => n).sort((a, b) => a - b)
    const spans = []
    for (const n of missed) {
      const last = spans.at(-1)
      if (last && n <= last[1] + 2) last[1] = n
      else spans.push([n, n])
    }
    return { path, code: lines.size, run: lines.size - missed.length, missed: spans.map(([a, b]) => (a === b ? `${a}` : `${a}-${b}`)).join(', ') }
  })
  say()
  say(`## Web (${runs.length} pages recorded)`)
  say()
  say('| file | lines run |')
  say('|---|---|')
  for (const r of rows.sort((a, b) => (a.code ? a.run / a.code : -1) - (b.code ? b.run / b.code : -1))) {
    say(`| ${r.path} | ${r.code ? `${((r.run / r.code) * 100).toFixed(1)}% of ${r.code}` : 'never loaded'} |`)
  }
  say()
  say('### Web lines no check runs')
  say()
  for (const r of rows) if (r.missed) say(`- ${r.path}: ${r.missed}`)
}

goReport()
webReport()
writeFileSync(join(COVER, 'report.md'), `${out.join('\n')}\n`)
for (const line of out) if (/^## |^### /.test(line)) console.log(line)
console.log(`\nreport: ${join(COVER, 'report.md')}`)
