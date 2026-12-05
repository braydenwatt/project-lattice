export const WORLD_ROOT = '/world/forever'
const MISSING = -32768

export interface Snapshot {
  bounds: { minX: number; maxX: number; minZ: number; maxZ: number }
  clearance: { origin: [number, number]; size: [number, number] }
  minecraft: string
  gameType: number
  lastPlayed: string
  player: {
    position: [number, number, number]
    rotation: [number, number]
    dimension: string
  } | null
  tiles: string[]
}

export async function loadSnapshot(signal: AbortSignal): Promise<Snapshot> {
  const response = await fetch(`${WORLD_ROOT}/snapshot.json`, { signal })
  if (!response.ok) throw new Error('Forever World snapshot is missing.')
  return response.json() as Promise<Snapshot>
}

export class Clearance {
  constructor(private readonly cells: DataView, private readonly layout: Snapshot['clearance']) {
    const [width, depth] = layout.size
    if (cells.byteLength !== 4 * width * depth) throw new Error('The saved clearance data is incomplete.')
  }

  static async load(snapshot: Snapshot, signal: AbortSignal) {
    const response = await fetch(`${WORLD_ROOT}/clearance.bin`, { signal })
    if (!response.ok) throw new Error('Saved camera clearance data is missing.')
    return new Clearance(new DataView(await response.arrayBuffer()), snapshot.clearance)
  }

  sample(x: number, z: number, floor = false) {
    const [originX, originZ] = this.layout.origin
    const [width, depth] = this.layout.size
    const dx = Math.floor(x) - originX
    const dz = Math.floor(z) - originZ
    if (dx < 0 || dx >= width || dz < 0 || dz >= depth) return null
    const offset = dx + dz * width + (floor ? width * depth : 0)
    const height = this.cells.getInt16(offset * 2, true)
    return height === MISSING ? null : height
  }

  highest(x: number, z: number, radius: number) {
    let highest = -Infinity
    for (let dz = -1; dz <= 1; dz++) {
      for (let dx = -1; dx <= 1; dx++) {
        const height = this.sample(x + dx * radius, z + dz * radius)
        if (height === null) return null
        highest = Math.max(highest, height)
      }
    }
    return highest
  }

  fit(eye: import('three').Vector3, margin = 1.35) {
    const floor = this.highest(eye.x, eye.z, 0.52)
    eye.y = Math.max(eye.y, (floor ?? 103) + margin)
    return eye
  }
}
