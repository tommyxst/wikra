import type { GraphEdge, GraphNode } from '../m2'

export type PositionedGraphNode = GraphNode & {
  x: number
  y: number
  viewDegree: number
}

function hashString(input: string): number {
  let hash = 2166136261
  for (let i = 0; i < input.length; i += 1) {
    hash ^= input.charCodeAt(i)
    hash = Math.imul(hash, 16777619)
  }
  return hash >>> 0
}

function clusterKeyOf(node: GraphNode): string {
  const folder = node.folder.trim()
  if (folder) {
    const slash = folder.indexOf('/')
    return slash >= 0 ? folder.slice(0, slash) : folder
  }
  return node.docType || 'root'
}

export function computeGraphLayout(
  nodes: GraphNode[],
  edges: GraphEdge[],
): PositionedGraphNode[] {
  if (nodes.length === 0) return []

  const nodeIds = new Set(nodes.map((n) => n.id))
  const degreeMap = new Map<string, number>()
  const adjPairs: Array<[string, string]> = []
  const seenPairs = new Set<string>()

  for (const edge of edges) {
    if (edge.from === edge.to || !nodeIds.has(edge.from) || !nodeIds.has(edge.to)) {
      continue
    }
    degreeMap.set(edge.from, (degreeMap.get(edge.from) ?? 0) + 1)
    degreeMap.set(edge.to, (degreeMap.get(edge.to) ?? 0) + 1)
    const pairKey = edge.from < edge.to ? `${edge.from}\0${edge.to}` : `${edge.to}\0${edge.from}`
    if (!seenPairs.has(pairKey)) {
      seenPairs.add(pairKey)
      adjPairs.push([edge.from, edge.to])
    }
  }

  const connected = nodes
    .filter((n) => (degreeMap.get(n.id) ?? 0) > 0)
    .sort((a, b) => a.id.localeCompare(b.id))
  const isolated = nodes
    .filter((n) => (degreeMap.get(n.id) ?? 0) === 0)
    .sort((a, b) => a.id.localeCompare(b.id))

  const posById = new Map<string, { x: number; y: number }>()

  if (connected.length > 0) {
    const clusterNames = Array.from(new Set(connected.map(clusterKeyOf))).sort((a, b) =>
      a.localeCompare(b),
    )
    const clusterIdxMap = new Map<string, number>()
    clusterNames.forEach((name, idx) => clusterIdxMap.set(name, idx))

    const clusterRadius =
      clusterNames.length <= 1 ? 0 : Math.max(70, Math.sqrt(connected.length) * 34)
    const clusterCounts = new Array<number>(clusterNames.length).fill(0)

    const count = connected.length
    const xs = new Float64Array(count)
    const ys = new Float64Array(count)
    const dxs = new Float64Array(count)
    const dys = new Float64Array(count)
    const idxById = new Map<string, number>()
    const clusterOfNode = new Int32Array(count)
    const hashes = new Uint32Array(count)
    const degs = new Float64Array(count)

    for (let i = 0; i < count; i += 1) {
      const node = connected[i]
      idxById.set(node.id, i)
      const cIdx = clusterIdxMap.get(clusterKeyOf(node)) ?? 0
      clusterOfNode[i] = cIdx
      const localIdx = clusterCounts[cIdx]
      clusterCounts[cIdx] = localIdx + 1

      const h = hashString(node.id)
      hashes[i] = h
      degs[i] = degreeMap.get(node.id) ?? 0

      const baseAngle =
        clusterNames.length <= 1 ? 0 : -Math.PI / 2 + (2 * Math.PI * cIdx) / clusterNames.length
      const centerX = clusterRadius * Math.cos(baseAngle)
      const centerY = clusterRadius * Math.sin(baseAngle)

      const spiralR = localIdx === 0 && count === 1 ? 0 : 18 * Math.sqrt(localIdx + 1)
      const spiralTheta = localIdx * 2.39996323 + ((h % 360) * Math.PI) / 1800
      xs[i] = centerX + spiralR * Math.cos(spiralTheta) + ((h % 13) - 6) * 0.4
      ys[i] = centerY + spiralR * Math.sin(spiralTheta) + (((h >> 5) % 13) - 6) * 0.4
    }

    const edgeIdxPairs: Array<[number, number, number]> = []
    for (const [fromId, toId] of adjPairs) {
      const u = idxById.get(fromId)
      const v = idxById.get(toId)
      if (u === undefined || v === undefined) continue
      const targetLen = 96 + Math.min(6, Math.max(degs[u], degs[v])) * 6
      edgeIdxPairs.push([u, v, targetLen])
    }

    const ITERATIONS = 160
    const CELL_SIZE = 220
    const clusterSumX = new Float64Array(clusterNames.length)
    const clusterSumY = new Float64Array(clusterNames.length)
    const clusterSize = new Int32Array(clusterNames.length)

    for (let iter = 0; iter < ITERATIONS; iter += 1) {
      const alpha = 1 - (0.96 * iter) / Math.max(1, ITERATIONS - 1)
      dxs.fill(0)
      dys.fill(0)

      // 1. Spatial hash repulsion (O(N) neighborhood)
      const grid = new Map<string, number[]>()
      for (let i = 0; i < count; i += 1) {
        const gx = Math.floor(xs[i] / CELL_SIZE)
        const gy = Math.floor(ys[i] / CELL_SIZE)
        const key = `${gx},${gy}`
        let bucket = grid.get(key)
        if (!bucket) {
          bucket = []
          grid.set(key, bucket)
        }
        bucket.push(i)
      }

      for (let i = 0; i < count; i += 1) {
        const gx = Math.floor(xs[i] / CELL_SIZE)
        const gy = Math.floor(ys[i] / CELL_SIZE)
        const hubI = connected[i].isHub ? 10 : 0

        for (let ox = -1; ox <= 1; ox += 1) {
          for (let oy = -1; oy <= 1; oy += 1) {
            const bucket = grid.get(`${gx + ox},${gy + oy}`)
            if (!bucket) continue
            for (let b = 0; b < bucket.length; b += 1) {
              const j = bucket[b]
              if (j <= i) continue

              let dx = xs[j] - xs[i]
              let dy = ys[j] - ys[i]
              let distSq = dx * dx + dy * dy
              if (distSq < 0.01) {
                const angle = ((hashes[i] ^ hashes[j]) % 360) * (Math.PI / 180)
                dx = Math.cos(angle) * 0.5
                dy = Math.sin(angle) * 0.5
                distSq = 0.25
              }

              const dist = Math.sqrt(distSq)
              const minSep = 56 + hubI + (connected[j].isHub ? 10 : 0)
              let push = 9200 / Math.max(distSq, 64)
              if (dist < minSep) {
                push += (minSep - dist) * 0.48
              }

              const fx = (dx / dist) * push
              const fy = (dy / dist) * push
              dxs[i] -= fx
              dys[i] -= fy
              dxs[j] += fx
              dys[j] += fy
            }
          }
        }
      }

      // 2. Edge springs
      for (let e = 0; e < edgeIdxPairs.length; e += 1) {
        const [u, v, targetLen] = edgeIdxPairs[e]
        const dx = xs[v] - xs[u]
        const dy = ys[v] - ys[u]
        const dist = Math.sqrt(dx * dx + dy * dy) || 0.01
        const force = 0.065 * (dist - targetLen)
        const fx = (dx / dist) * force
        const fy = (dy / dist) * force
        dxs[u] += fx
        dys[u] += fy
        dxs[v] -= fx
        dys[v] -= fy
      }

      // 3. Cluster cohesion & gentle center gravity
      clusterSumX.fill(0)
      clusterSumY.fill(0)
      clusterSize.fill(0)
      for (let i = 0; i < count; i += 1) {
        const c = clusterOfNode[i]
        clusterSumX[c] += xs[i]
        clusterSumY[c] += ys[i]
        clusterSize[c] += 1
      }

      const maxStep = 28 * alpha
      for (let i = 0; i < count; i += 1) {
        const c = clusterOfNode[i]
        const cSize = clusterSize[c] || 1
        const cMeanX = clusterSumX[c] / cSize
        const cMeanY = clusterSumY[c] / cSize

        dxs[i] += (cMeanX - xs[i]) * 0.014 - xs[i] * 0.022
        dys[i] += (cMeanY - ys[i]) * 0.014 - ys[i] * 0.022

        const stepLen = Math.hypot(dxs[i], dys[i])
        if (stepLen > 0) {
          const applied = Math.min(stepLen, maxStep)
          xs[i] += (dxs[i] / stepLen) * applied
          ys[i] += (dys[i] / stepLen) * applied
        }
      }
    }

    // Center connected component bounding center back around (0, 0)
    let sumX = 0
    let sumY = 0
    for (let i = 0; i < count; i += 1) {
      sumX += xs[i]
      sumY += ys[i]
    }
    const offsetX = sumX / count
    const offsetY = sumY / count
    for (let i = 0; i < count; i += 1) {
      posById.set(connected[i].id, {
        x: Math.round((xs[i] - offsetX) * 10) / 10,
        y: Math.round((ys[i] - offsetY) * 10) / 10,
      })
    }
  }

  // Place isolated (viewDegree === 0) nodes cleanly without collision
  if (isolated.length > 0) {
    if (connected.length === 0) {
      isolated.forEach((node, idx) => {
        const r = isolated.length === 1 ? 0 : 56 * Math.sqrt(idx + 0.5)
        const theta = idx * 2.39996323
        posById.set(node.id, {
          x: Math.round(r * Math.cos(theta) * 10) / 10,
          y: Math.round(r * Math.sin(theta) * 10) / 10,
        })
      })
    } else {
      let maxConnectedDist = 0
      for (const node of connected) {
        const p = posById.get(node.id)
        if (!p) continue
        const d = Math.hypot(p.x, p.y)
        if (d > maxConnectedDist) maxConnectedDist = d
      }
      let ringRadius = maxConnectedDist + 78
      const ringGap = 64
      const minArcStep = 68
      let cursor = 0
      let ringIdx = 0

      while (cursor < isolated.length) {
        const capacity = Math.max(8, Math.floor((2 * Math.PI * ringRadius) / minArcStep))
        const sliceCount = Math.min(capacity, isolated.length - cursor)
        const phase = ringIdx * 0.42
        for (let k = 0; k < sliceCount; k += 1) {
          const angle = -Math.PI / 2 + phase + (2 * Math.PI * k) / sliceCount
          const node = isolated[cursor + k]
          posById.set(node.id, {
            x: Math.round(ringRadius * Math.cos(angle) * 10) / 10,
            y: Math.round(ringRadius * Math.sin(angle) * 10) / 10,
          })
        }
        cursor += sliceCount
        ringRadius += ringGap
        ringIdx += 1
      }
    }
  }

  return nodes.map((n) => {
    const pos = posById.get(n.id) ?? { x: 0, y: 0 }
    return {
      ...n,
      x: pos.x,
      y: pos.y,
      viewDegree: degreeMap.get(n.id) ?? 0,
    }
  })
}
