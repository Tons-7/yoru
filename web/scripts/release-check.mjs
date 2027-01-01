import { spawn } from 'node:child_process'
import { createWriteStream, existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { dirname, join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { keepTools } from './harness-lib.mjs'

const scriptDir = dirname(fileURLToPath(import.meta.url))
const webDir = resolve(scriptDir, '..')
const repo = resolve(webDir, '..')
const logs = join(tmpdir(), 'yoru-release-check')

const ALONE = true

const CHECKS = [
  ['player-check.mjs'],
  ['features-check.mjs', {}, ALONE],
  ['recovery-check.mjs'],
  ['thumbs-check.mjs'],
  ['prefs-scope-check.mjs'],
  ['profile-menu-check.mjs'],
  ['about-folders-check.mjs'],
  ['alerts-check.mjs'],
  ['notifications-fresh-check.mjs'],
  ['avatar-check.mjs'],
  ['anime4k-tiers-check.mjs', { HEADLESS: '1' }, ALONE],
  ['autodelete-check.mjs', { YORU_EXTRA_CONFIG: '' }, ALONE],
  ['autonext-seek-check.mjs'],
  ['backup-check.mjs'],
  ['screenshot-check.mjs'],
  ['browse-filters-check.mjs', {}, ALONE],
  ['browse-paging-check.mjs', {}, ALONE],
  ['cast-check.mjs'],
  ['change-release-check.mjs'],
  ['continue-next-check.mjs'],
  ['downloads-fresh-check.mjs'],
  ['downloads-groups-check.mjs'],
  ['downloads-pack-check.mjs'],
  ['one-video-check.mjs'],
  ['downloads-order-check.mjs'],
  ['downloads-look-check.mjs'],
  ['downloads-pace-check.mjs'],
  ['episode-download-check.mjs'],
  ['episodes-found-check.mjs'],
  ['fs-autonext-check.mjs'],
  ['fullscreen-check.mjs'],
  ['home-rails-check.mjs', {}, ALONE],
  ['host-check.mjs', {}, ALONE],
  ['hover-panel-check.mjs', {}, ALONE],
  ['keys-a11y-check.mjs'],
  ['layout-bits-check.mjs', {}, ALONE],
  ['phone-check.mjs'],
  ['subtitles-check.mjs'],
  ['subs-start-check.mjs', { YORU_FONTS: '1' }],
  ['decode-check.mjs', { YORU_HEVC: '1' }],
  ['mp3-sound-check.mjs'],
  ['network-check.mjs'],
  ['list-state-check.mjs', {}, ALONE],
  ['library-edit-check.mjs'],
  ['live-refresh-check.mjs', {}, ALONE],
  ['lossless-audio-check.mjs'],
  ['no-transcoder-check.mjs', { BIN_ONLY: 'none' }],
  ['notices-check.mjs', {}, ALONE],
  ['pair-check.mjs'],
  ['airplay-check.mjs'],
  ['picks-check.mjs', {}, ALONE],
  ['people-check.mjs', {}, ALONE],
  ['miniplayer-check.mjs'],
  ['together-check.mjs', { YORU_TOGETHER_LOCAL: 'room' }],
  ['motion-check.mjs', { YORU_TOGETHER_LOCAL: 'room' }, ALONE],
  ['offline-check.mjs'],
  ['over-budget-note-check.mjs'],
  ['pip-check.mjs'],
  ['prefetch-check.mjs', { YORU_EXTRA_CONFIG: '' }, ALONE],
  ['episode-list-check.mjs'],
  ['related-check.mjs', {}, ALONE],
  ['releases-check.mjs', {}, ALONE],
  ['saved-copy-check.mjs', {}, ALONE],
  ['stuck-check.mjs'],
  ['freshness-check.mjs', {}, ALONE],
  ['seek-spinner-check.mjs'],
  ['segmented-scroll-check.mjs'],
  ['scroll-steady-check.mjs'],
  ['settings-check.mjs'],
  ['setup-transcoder-check.mjs', { BIN_ONLY: 'ffmpeg' }],
  ['shortcuts-check.mjs'],
  ['sites-check.mjs'],
  ['skips-check.mjs'],
  ['show-groups-check.mjs'],
  ['starting-note-check.mjs'],
  ['studio-check.mjs', {}, ALONE],
  ['subs-recovery-check.mjs', { HEADLESS: '1' }, ALONE],
  ['subtitle-look-check.mjs'],
  ['themes-check.mjs'],
  ['tour-check.mjs', {}, ALONE],
  ['ui-bits-check.mjs'],
  ['ui-shared-check.mjs'],
  ['unconvertible-check.mjs'],
  ['vlc-check.mjs'],
  ['watching-check.mjs'],
  ['pip-end-check.mjs'],
  ['stream-holds-check.mjs'],
  ['wifi-drop-check.mjs'],
  ['exit-log-check.mjs'],
  ['sound-check.mjs'],
  ['access-approval-check.mjs', { YORU_TEST_CERT: 'phone.test' }, ALONE],

  ['new-features-check.mjs'],
  ['ui-look-check.mjs', {}, ALONE],
  ['autodelete-pack-check.mjs', { YORU_EXTRA_CONFIG: '' }, ALONE],
  ['subs-skip-check.mjs', { YORU_EXTRA_CONFIG: '' }, ALONE],
]

const STANDALONE = new Set(['folders-config-check.mjs', 'setup-check.mjs', 'sources-check.mjs', 'update-check.mjs',
  'format-check.mjs', 'notes-check.mjs', 'library-text-check.mjs'])

const WINDOWS_ONLY = new Map([['subs-start-check.mjs', 'needs the Windows fonts'], ['vlc-check.mjs', 'watches VLC through tasklist']])

const only = process.argv.slice(2)
const checks = only.length
  ? only.filter((name) => !STANDALONE.has(name)).map((name) => CHECKS.find(([c]) => c === name) ?? [name])
  : CHECKS.filter(([name]) => process.platform === 'win32' || !WINDOWS_ONLY.has(name))
const binDir = resolve(process.env.YORU_BIN_DIR ?? join(tmpdir(), 'yoru-e2e-bin'))
const exe = join(binDir, process.platform === 'win32' ? 'yoru.exe' : 'yoru')
const asked = Math.trunc(Number(process.env.LANES || 4))
const LANES = Number.isNaN(asked) ? 4 : Math.max(1, Math.min(asked, 5))
const failed = []

const step = (name, cmd, cwd, env = {}) =>
  new Promise((done) => {
    console.log(`\n▶ ${name}`)
    const child = spawn(cmd, [], { cwd, shell: true, stdio: ['ignore', 'pipe', 'pipe'], env: { ...process.env, ...env } })
    const log = createWriteStream(join(logs, `${name.replaceAll(' ', '-')}.log`))
    for (const out of [child.stdout, child.stderr]) {
      out.on('data', (chunk) => {
        process.stdout.write(chunk)
        log.write(chunk)
      })
    }
    child.on('close', (code) => {
      log.end()
      if (code !== 0) failed.push(name)
      done(code === 0)
    })
  })

function runCheck([name, env = {}], port) {
  return new Promise((done) => {
    const started = Date.now()
    const { BIN_ONLY: _bin, YORU_ANIME: _anime, YORU_EXTRA_CONFIG: _config, ...shell } = process.env
    const child = spawn(process.execPath, [join(scriptDir, 'run-player-check.mjs'), name], {
      cwd: webDir,
      env: { ...shell, ...env, PORT: String(port), SKIP_BUILD: '1' },
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    const log = createWriteStream(join(logs, name.replace(/\.mjs$/, '.log')))
    let said = ''
    child.stdout.on('data', (chunk) => (said += chunk))
    child.stdout.pipe(log)
    child.stderr.pipe(log)
    child.on('close', (code) => {
      const secs = Math.round((Date.now() - started) / 1000)
      console.log(`  ${code === 0 ? '✓' : '✗'} ${name} (${secs}s)`)
      for (const line of said.split('\n').filter((l) => /^\s*skip\b/i.test(l))) console.log(`      ${line.trim()}`)
      if (code !== 0) failed.push(name)
      done()
    })
  })
}

rmSync(logs, { recursive: true, force: true })
mkdirSync(logs, { recursive: true })
if (!only.length && process.env.YORU_COVER) {
  for (const [folder, recorded] of [['go', /^cov(meta|counters)\./], ['web', /^\d+-\d+\.json$/]]) {
    const dir = join(resolve(process.env.YORU_COVER), folder)
    for (const f of existsSync(dir) ? readdirSync(dir) : []) if (recorded.test(f)) rmSync(join(dir, f))
  }
}

if (!only.length && process.env.SKIP_GO !== '1' && (await step('go vet', 'go vet ./...', repo))) await step('go test', 'go test ./...', repo)
if (!only.length && process.env.SKIP_GO !== '1') {
  for (const os of ['windows', 'linux', 'darwin']) await step(`go vet ${os}`, 'go vet ./...', repo, { GOOS: os, CGO_ENABLED: '0' })
}
if (!only.length) await step('lint', 'pnpm lint', webDir)
if (!only.length) await step('format helpers', 'node scripts/format-check.mjs', webDir)
if (!only.length) await step('release notes', 'node scripts/notes-check.mjs', webDir)
if (!only.length) await step('library text', 'node scripts/library-text-check.mjs', webDir)

let built = process.env.SKIP_BUILD === '1'
if (!built) {
  const gui = process.platform === 'win32' ? '-ldflags "-H windowsgui" ' : ''
  const cover = process.env.YORU_COVER ? '-cover -covermode=atomic -coverpkg=yoru/... -tags yorucover ' : ''
  const exeMark = join(binDir, 'cover.mark')
  rmSync(exeMark, { force: true })
  built = (await step('web build', 'pnpm run build', webDir)) && (await step('server build', `go build ${gui}${cover}-o "${exe}" ./cmd/yoru`, repo))
  if (built && cover) {
    writeFileSync(join(webDir, 'dist', '.cover'), '')
    writeFileSync(exeMark, '')
  }
}

if (built && !only.length && process.platform === 'win32') await step('self-update', 'node scripts/update-check.mjs', webDir)
if (built && !only.length && process.platform !== 'win32') {
  console.log('\n▶ self-update: skipped, its check builds Windows programs')
  for (const [name, why] of WINDOWS_ONLY) console.log(`▶ ${name}: skipped, it ${why}`)
}
if (built && !only.length) await step('setup guide', 'node scripts/setup-check.mjs', webDir, { SKIP_BUILD: '1' })
if (built) keepTools(join(repo, 'bin'))
if (built && !only.length) {
  await step('custom folders', 'node scripts/folders-config-check.mjs', webDir, { YORU_EXE: exe })
  await step('no release sites', 'node scripts/sources-check.mjs', webDir, { SKIP_BUILD: '1' })
}
if (built) {
  for (const name of only.filter((n) => STANDALONE.has(n))) {
    await step(name.replace(/\.mjs$/, ''), `node scripts/${name}`, webDir, { YORU_EXE: exe, SKIP_BUILD: '1' })
  }
}

if (built && checks.length) {
  console.log(`\n▶ ${checks.length} checks (logs: ${logs})`)
  const alone = checks.filter(([, , a]) => a)
  const rest = checks.filter(([, , a]) => !a)
  const lane = async (queue, port) => {
    for (let next = queue.shift(); next; next = queue.shift()) await runCheck(next, port)
  }
  await Promise.all([lane(alone, 4400), ...Array.from({ length: LANES }, (_, i) => lane(rest, 4410 + 10 * i))])
}

if (!only.length) {
  console.log('\nnot gated here: smooth-check.mjs and subs-sync-check.mjs (need a real window; run them headed by hand),')
  console.log('gpu-video-check.mjs (opens mpv and VLC) and subs-live-check.mjs (needs a live release)')
}
console.log(failed.length ? `\n✗ failed: ${failed.join(', ')}` : '\n✓ all passed')
process.exitCode = failed.length ? 1 : 0
