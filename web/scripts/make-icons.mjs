import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { chromium } from 'playwright'

const svg = readFileSync('public/icon.svg', 'utf8')
const fullBleed = svg.replace(' rx="112"', '')
const windowsIcon = '../desktop/assets/yoru.ico'
const windowsSizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]

const browser = await chromium.launch()

async function draw(size, source) {
  const page = await browser.newPage({ viewport: { width: size, height: size } })
  await page.setContent(`<style>body{margin:0}svg{display:block;width:${size}px;height:${size}px}</style>${source}`)
  const picture = await page.screenshot({ omitBackground: true })
  await page.close()
  return picture
}

function packed(pictures) {
  const head = Buffer.alloc(6 + 16 * pictures.length)
  head.writeUInt16LE(1, 2)
  head.writeUInt16LE(pictures.length, 4)
  let at = head.length
  pictures.forEach(({ size, picture }, index) => {
    const line = 6 + 16 * index
    head.writeUInt8(size % 256, line)
    head.writeUInt8(size % 256, line + 1)
    head.writeUInt16LE(1, line + 4)
    head.writeUInt16LE(32, line + 6)
    head.writeUInt32LE(picture.length, line + 8)
    head.writeUInt32LE(at, line + 12)
    at += picture.length
  })
  return Buffer.concat([head, ...pictures.map(({ picture }) => picture)])
}

for (const [name, size, source] of [
  ['icon-192.png', 192, svg],
  ['icon-512.png', 512, svg],
  ['icon-maskable-512.png', 512, fullBleed],
]) {
  writeFileSync(`public/${name}`, await draw(size, source))
  console.log(`public/${name}`)
}

if (existsSync(windowsIcon)) {
  const pictures = []
  for (const size of windowsSizes) pictures.push({ size, picture: await draw(size, svg) })
  writeFileSync(windowsIcon, packed(pictures))
  console.log(windowsIcon)
}
await browser.close()
