import { copyFileSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { join, relative, resolve } from 'node:path'
import { deflateRawSync, deflateSync } from 'node:zlib'
import { build } from 'esbuild'

const rootDir = resolve(import.meta.dirname, '..')
const distDir = join(rootDir, 'dist')
const iconsDir = join(distDir, 'icons')
const zipOutput = join(rootDir, 'wikra-web-clipper-mv3.zip')

// Minimal CRC32 table for both PNG chunks and ZIP entries
const crcTable = new Uint32Array(256)
for (let i = 0; i < 256; i += 1) {
  let c = i
  for (let k = 0; k < 8; k += 1) {
    c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
  }
  crcTable[i] = c >>> 0
}

function crc32(buf) {
  let c = 0xffffffff
  for (let i = 0; i < buf.length; i += 1) {
    c = crcTable[(c ^ buf[i]) & 0xff] ^ (c >>> 8)
  }
  return (c ^ 0xffffffff) >>> 0
}

function pngChunk(type, data) {
  const len = Buffer.alloc(4)
  len.writeUInt32BE(data.length, 0)
  const typeBuf = Buffer.from(type, 'ascii')
  const crcInput = Buffer.concat([typeBuf, data])
  const crcBuf = Buffer.alloc(4)
  crcBuf.writeUInt32BE(crc32(crcInput), 0)
  return Buffer.concat([len, typeBuf, data, crcBuf])
}

/**
 * Generates a crisp Wikra icon PNG (rounded dark-teal tile with bright lightning mark).
 */
function createWikraIconPng(size) {
  const pixels = Buffer.alloc(size * (size * 4 + 1))
  const radius = size * 0.22
  const bgR = 23, bgG = 35, bgB = 38
  const borderR = 62, borderG = 148, borderB = 132
  const fgR = 92, fgG = 212, fgB = 190

  const tri = (px, py, ax, ay, bx, by, cx, cy) => {
    const d1 = (px - bx) * (ay - by) - (ax - bx) * (py - by)
    const d2 = (px - cx) * (by - cy) - (bx - cx) * (py - cy)
    const d3 = (px - ax) * (cy - ay) - (cx - ax) * (py - ay)
    const hasNeg = d1 < 0 || d2 < 0 || d3 < 0
    const hasPos = d1 > 0 || d2 > 0 || d3 > 0
    return !(hasNeg && hasPos)
  }

  for (let y = 0; y < size; y += 1) {
    const rowStart = y * (size * 4 + 1)
    pixels[rowStart] = 0
    for (let x = 0; x < size; x += 1) {
      const cx = x + 0.5
      const cy = y + 0.5
      const half = size / 2
      const qx = Math.abs(cx - half) - (half - radius)
      const qy = Math.abs(cy - half) - (half - radius)
      const dist = Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - radius

      const offset = rowStart + 1 + x * 4
      if (dist > 0.5) {
        pixels[offset] = 0
        pixels[offset + 1] = 0
        pixels[offset + 2] = 0
        pixels[offset + 3] = 0
        continue
      }

      const alpha = dist > -0.5 ? Math.round((0.5 - dist) * 255) : 255
      const nx = cx / size
      const ny = cy / size
      const inBolt =
        tri(nx, ny, 0.57, 0.16, 0.25, 0.55, 0.52, 0.55)
        || tri(nx, ny, 0.43, 0.84, 0.75, 0.45, 0.48, 0.45)

      if (inBolt) {
        pixels[offset] = fgR
        pixels[offset + 1] = fgG
        pixels[offset + 2] = fgB
        pixels[offset + 3] = alpha
      } else if (dist > -Math.max(1.2, size * 0.06)) {
        pixels[offset] = borderR
        pixels[offset + 1] = borderG
        pixels[offset + 2] = borderB
        pixels[offset + 3] = alpha
      } else {
        pixels[offset] = bgR
        pixels[offset + 1] = bgG
        pixels[offset + 2] = bgB
        pixels[offset + 3] = alpha
      }
    }
  }

  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(size, 0)
  ihdr.writeUInt32BE(size, 4)
  ihdr[8] = 8
  ihdr[9] = 6
  ihdr[10] = 0
  ihdr[11] = 0
  ihdr[12] = 0

  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])
  const idat = deflateSync(pixels, { level: 9 })
  return Buffer.concat([
    signature,
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', idat),
    pngChunk('IEND', Buffer.alloc(0)),
  ])
}

function collectFiles(dir) {
  const out = []
  for (const name of readdirSync(dir)) {
    const full = join(dir, name)
    if (statSync(full).isDirectory()) {
      out.push(...collectFiles(full))
    } else {
      out.push(full)
    }
  }
  return out
}

function createZip(sourceDir, outFile) {
  const files = collectFiles(sourceDir)
  const localParts = []
  const centralParts = []
  let offset = 0

  for (const file of files) {
    const relPath = relative(sourceDir, file).replaceAll('\\', '/')
    const nameBuf = Buffer.from(relPath, 'utf8')
    const raw = readFileSync(file)
    const compressed = deflateRawSync(raw, { level: 9 })
    const useDeflate = compressed.length < raw.length
    const data = useDeflate ? compressed : raw
    const method = useDeflate ? 8 : 0
    const checksum = crc32(raw)

    const local = Buffer.alloc(30)
    local.writeUInt32LE(0x04034b50, 0)
    local.writeUInt16LE(20, 4)
    local.writeUInt16LE(0x0800, 6)
    local.writeUInt16LE(method, 8)
    local.writeUInt16LE(0, 10)
    local.writeUInt16LE(0x5921, 12)
    local.writeUInt32LE(checksum, 14)
    local.writeUInt32LE(data.length, 18)
    local.writeUInt32LE(raw.length, 22)
    local.writeUInt16LE(nameBuf.length, 26)
    local.writeUInt16LE(0, 28)

    localParts.push(local, nameBuf, data)

    const central = Buffer.alloc(46)
    central.writeUInt32LE(0x02014b50, 0)
    central.writeUInt16LE(20, 4)
    central.writeUInt16LE(20, 6)
    central.writeUInt16LE(0x0800, 8)
    central.writeUInt16LE(method, 10)
    central.writeUInt16LE(0, 12)
    central.writeUInt16LE(0x5921, 14)
    central.writeUInt32LE(checksum, 16)
    central.writeUInt32LE(data.length, 20)
    central.writeUInt32LE(raw.length, 24)
    central.writeUInt16LE(nameBuf.length, 28)
    central.writeUInt16LE(0, 30)
    central.writeUInt16LE(0, 32)
    central.writeUInt16LE(0, 34)
    central.writeUInt16LE(0, 36)
    central.writeUInt32LE(0, 38)
    central.writeUInt32LE(offset, 42)

    centralParts.push(central, nameBuf)
    offset += local.length + nameBuf.length + data.length
  }

  const centralDir = Buffer.concat(centralParts)
  const eocd = Buffer.alloc(22)
  eocd.writeUInt32LE(0x06054b50, 0)
  eocd.writeUInt16LE(0, 4)
  eocd.writeUInt16LE(0, 6)
  eocd.writeUInt16LE(files.length, 8)
  eocd.writeUInt16LE(files.length, 10)
  eocd.writeUInt32LE(centralDir.length, 12)
  eocd.writeUInt32LE(offset, 16)
  eocd.writeUInt16LE(0, 20)

  writeFileSync(outFile, Buffer.concat([...localParts, centralDir, eocd]))
}

async function main() {
  rmSync(distDir, { recursive: true, force: true })
  mkdirSync(iconsDir, { recursive: true })

  for (const size of [16, 32, 48, 128]) {
    writeFileSync(join(iconsDir, `icon-${size}.png`), createWikraIconPng(size))
  }

  await Promise.all([
    build({
      entryPoints: [join(rootDir, 'src', 'background.ts')],
      outfile: join(distDir, 'background.js'),
      bundle: true,
      format: 'esm',
      target: 'chrome116',
      minify: false,
      sourcemap: false,
    }),
    build({
      entryPoints: [join(rootDir, 'src', 'popup.ts')],
      outfile: join(distDir, 'popup.js'),
      bundle: true,
      format: 'iife',
      target: 'chrome116',
      minify: false,
      sourcemap: false,
    }),
    build({
      entryPoints: [join(rootDir, 'src', 'extractor.ts')],
      outfile: join(distDir, 'extractor.js'),
      bundle: true,
      format: 'iife',
      target: 'chrome116',
      minify: false,
      sourcemap: false,
    }),
  ])

  copyFileSync(join(rootDir, 'manifest.json'), join(distDir, 'manifest.json'))
  copyFileSync(join(rootDir, 'src', 'popup.html'), join(distDir, 'popup.html'))
  copyFileSync(join(rootDir, 'src', 'popup.css'), join(distDir, 'popup.css'))

  createZip(distDir, zipOutput)
  console.log(`Built extension into ${distDir} and ${zipOutput}`)
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
