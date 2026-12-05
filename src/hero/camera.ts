import { CatmullRomCurve3, MathUtils, Vector3 } from 'three'
import type { Clearance, Snapshot } from './snapshot'

export type HeroMode = 'overview' | 'explore' | 'returning' | 'entering' | 'ready'

export interface Pose {
  eye: Vector3
  target: Vector3
  fov: number
}

export interface Entry {
  description: string
  sample: (progress: number) => Pose
}

/** A launch coordinator can interrupt the camera timeline at any time. */
export interface EntryProgress {
  tick(ms: number): { progress: number; ready: boolean }
}

export class SimulatedEntryProgress implements EntryProgress {
  private elapsed = 0
  constructor(private readonly duration = 8400) {}

  tick(ms: number) {
    this.elapsed = Math.min(this.duration, this.elapsed + ms)
    return { progress: this.elapsed / this.duration, ready: this.elapsed === this.duration }
  }
}

const radians = MathUtils.degToRad

function lookDirection(yaw: number, pitch: number) {
  return new Vector3(
    -Math.sin(radians(yaw)) * Math.cos(radians(pitch)),
    -Math.sin(radians(pitch)),
    Math.cos(radians(yaw)) * Math.cos(radians(pitch)),
  )
}

function mix(from: number, to: number, t: number) {
  return MathUtils.lerp(from, to, t)
}

export function blendPose(from: Pose, to: Pose, time: number): Pose {
  const t = MathUtils.smoothstep(time, 0, 1)
  return {
    eye: from.eye.clone().lerp(to.eye, t),
    target: from.target.clone().lerp(to.target, t),
    fov: mix(from.fov, to.fov, t),
  }
}

export function overviewPose(seconds: number): Pose {
  return {
    eye: new Vector3(444 + Math.sin(seconds / 19) * 5.2, 112 + Math.sin(seconds / 24) * 1.1, -211 - Math.sin(seconds / 19) * 3.2),
    target: new Vector3(527 + Math.sin(seconds / 23) * 2.3, 78, -283),
    fov: 55,
  }
}

function viewpoint(snapshot: Snapshot, clearance: Clearance) {
  const player = snapshot.player
  const scenic = {
    eye: clearance.fit(new Vector3(518.5, 71, -286.5)),
    direction: lookDirection(0, 1),
    description: 'Ended at the settlement overlook. The saved player position is unavailable in this rendered area.',
  }
  if (player?.dimension !== 'minecraft:overworld') return scenic

  const [x, y, z] = player.position
  const [yaw, pitch] = player.rotation
  const surface = clearance.highest(x, z, 0.55)
  if (surface === null) return scenic
  const direction = lookDirection(yaw, MathUtils.clamp(pitch, -8, 8))
  if (y + 1.62 >= surface + 1.2) {
    return {
      eye: new Vector3(x, y + 1.62, z),
      direction,
      description: 'Reached the saved position above ground.',
    }
  }

  const forward = lookDirection(yaw, 0)
  const side = new Vector3(forward.z, 0, -forward.x)
  // Try open ground behind the saved view, then a balcony-height shoreline viewpoint.
  for (const distance of [8, 10, 12, 14, 17, 21, 25]) {
    for (const lateral of [0, 2, -2, 4, -4, 6, -6]) {
      const candidate = new Vector3(x, 0, z).addScaledVector(forward, -distance).addScaledVector(side, lateral)
      const top = clearance.sample(candidate.x, candidate.z)
      const floor = clearance.sample(candidate.x, candidate.z, true)
      const nearby = clearance.highest(candidate.x, candidate.z, 0.55)
      if (top === null || floor === null || nearby === null || top !== floor || nearby > top + 0.5 || top > y + 4) continue
      candidate.y = nearby + 1.62
      return {
        eye: candidate,
        direction,
        description: 'Ended beside the saved position. The player was under a roof, so the approach stays outdoors.',
      }
    }
  }
  return {
    ...scenic,
    direction,
    description: 'Ended at the shoreline overlook. The saved position is covered and no clear ground-level approach was found.',
  }
}

export function planEntry(start: Pose, snapshot: Snapshot, clearance: Clearance): Entry {
  const end = viewpoint(snapshot, clearance)
  const endTarget = end.eye.clone().addScaledVector(end.direction, 48)
  const north = Math.min(-311, end.eye.z - 21)
  const path = new CatmullRomCurve3([
    start.eye,
    clearance.fit(new Vector3(467, 107, -270), 5),
    clearance.fit(new Vector3(494, 93, north - 22), 5),
    clearance.fit(new Vector3(end.eye.x - 5, Math.max(end.eye.y + 14, 80), north), 4),
    clearance.fit(new Vector3(end.eye.x - 1, end.eye.y + 4.8, end.eye.z - 8), 2),
    end.eye,
  ], false, 'centripetal')
  const focus = new CatmullRomCurve3([
    start.target, new Vector3(531, 79, -303), new Vector3(544, 74, -304),
    new Vector3(537, 70, -258), endTarget,
  ], false, 'centripetal')

  return {
    description: end.description,
    sample(progress) {
      // Eased endpoints, with deliberate forward motion through the middle of the flight.
      const t = MathUtils.smoothstep(progress, 0, 1)
      const eye = path.getPoint(t)
      clearance.fit(eye)
      const target = focus.getPoint(t)
      return { eye, target, fov: mix(start.fov, 65, MathUtils.smoothstep(t, 0.15, 0.95)) }
    },
  }
}
