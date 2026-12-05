import { invoke } from '@tauri-apps/api/core'
import { Spherical, Vector3 } from 'three'
import { blendPose, overviewPose, planEntry } from './camera'
import type { Entry, HeroMode, Pose } from './camera'
import type { Clearance, Snapshot } from './snapshot'

export type Treatment = 'baseline' | 'clear' | 'amber' | 'blue' | 'neutral'

export type TerrainQuality = 'hybrid' | 'cinematic' | 'standard' | 'surface' | 'voxel'

export interface Sample {
  readyMs: number
  fps: number
  submitMs: number
  triangles: number
}

interface FrameFeedback {
  sample: Sample | null
  fault: string | null
  pending_tiles: boolean
}

interface Callbacks {
  ready(): void
  mode(mode: HeroMode, notice?: string): void
  sample(result: Sample): void
  fault(message: string): void
}

interface Blend {
  from: Pose
  to: Pose
  time: number
  duration: number
  next: 'overview' | 'explore'
}

export class NativeHero {
  private current = overviewPose(0)
  private mode: HeroMode = 'overview'
  private entry: { path: Entry; elapsed: number } | null = null
  private blend: Blend | null = null
  private enabled = false
  private reduced = false
  private ready = false
  private startupElapsed = 0
  private lastSample: Sample | null = null
  private stopped = false
  private pending = false
  private pendingTiles = false
  private dirty = true
  private frame = 0
  private lastDraw = 0
  private idleTime = 0
  private readonly resize = new ResizeObserver(() => this.invalidate())

  constructor(
    private readonly element: HTMLElement,
    private readonly snapshot: Snapshot,
    private readonly clearance: Clearance,
    private readonly grade: Treatment,
    private readonly quality: TerrainQuality,
    private readonly callbacks: Callbacks,
    private readonly scaleLimit = 1.5,
  ) {
    this.resize.observe(element)
  }

  setEnabled(enabled: boolean) {
    if (enabled === this.enabled) return
    this.enabled = enabled
    this.lastDraw = 0
    if (enabled) this.invalidate()
    else {
      cancelAnimationFrame(this.frame)
      this.frame = 0
    }
  }

  setReducedMotion(reduced: boolean) {
    if (reduced === this.reduced) return
    this.reduced = reduced
    if (reduced && this.mode === 'overview') {
      this.idleTime = 0
      this.current = overviewPose(0)
    }
    if (reduced && this.entry) this.returnToOverview()
    if (reduced && this.blend) this.blend.duration = 0
    this.invalidate()
  }

  explore() {
    if (this.ready && this.mode === 'overview') this.setMode('explore')
  }

  move(drag: 'orbit' | 'pan', x: number, y: number) {
    if (this.mode !== 'explore' || this.blend || (!x && !y)) return
    const offset = this.current.eye.clone().sub(this.current.target)
    if (drag === 'orbit') {
      const spherical = new Spherical().setFromVector3(offset)
      spherical.theta -= x * 0.005
      spherical.phi = Math.min(1.49, Math.max(0.18, spherical.phi - y * 0.005))
      this.current.eye.setFromSpherical(spherical).add(this.current.target)
    } else {
      const right = new Vector3().crossVectors(new Vector3(0, 1, 0), offset).normalize()
      const forward = new Vector3(-right.z, 0, right.x)
      const scale = offset.length() * 0.0013
      const step = right.multiplyScalar(-x * scale).addScaledVector(forward, -y * scale)
      const target = this.current.target.clone().add(step)
      const bounds = this.snapshot.bounds
      target.x = Math.min(bounds.maxX, Math.max(bounds.minX, target.x))
      target.z = Math.min(bounds.maxZ, Math.max(bounds.minZ, target.z))
      this.current.eye.add(target.clone().sub(this.current.target))
      this.current.target.copy(target)
    }
    this.clearance.fit(this.current.eye, 1.4)
    this.invalidate()
  }

  zoom(delta: number) {
    if (this.mode !== 'explore' || this.blend) return
    const offset = this.current.eye.clone().sub(this.current.target)
    const distance = Math.min(192, Math.max(48, offset.length() * Math.exp(delta * 0.0014)))
    this.current.eye.copy(this.current.target).add(offset.setLength(distance))
    this.clearance.fit(this.current.eye, 1.4)
    this.invalidate()
  }

  resetExplore() {
    if (this.mode !== 'explore') return
    this.startBlend('explore', 650)
  }

  returnToOverview() {
    if (this.mode === 'overview' || this.mode === 'returning') return
    this.entry = null
    this.idleTime = 0
    this.startBlend('overview', 1050)
    if (this.blend) this.setMode('returning')
  }

  beginLaunchApproach() {
    if (!this.ready || this.mode !== 'overview' || this.reduced) return
    this.entry = { path: planEntry(this.current, this.snapshot, this.clearance), elapsed: 0 }
    this.setMode('entering')
  }

  dispose() {
    this.stopped = true
    cancelAnimationFrame(this.frame)
    this.resize.disconnect()
  }

  private startBlend(next: Blend['next'], duration: number) {
    if (this.reduced) {
      this.current = overviewPose(0)
      this.blend = null
      this.setMode(next)
      return
    }
    this.blend = { from: this.current, to: overviewPose(0), time: 0, duration, next }
    this.invalidate()
  }

  private setMode(mode: HeroMode, notice?: string) {
    this.mode = mode
    this.callbacks.mode(mode, notice)
    this.invalidate()
  }

  private invalidate() {
    this.dirty = true
    this.wake()
  }

  private wake() {
    if (this.enabled && !this.stopped && !this.frame) this.frame = requestAnimationFrame(this.tick)
  }

  private advance(delta: number) {
    if (this.blend) {
      const blend = this.blend
      blend.time += delta
      const t = blend.duration ? Math.min(1, blend.time / blend.duration) : 1
      this.current = blendPose(blend.from, blend.to, t)
      this.clearance.fit(this.current.eye, 1.25)
      if (t === 1) {
        this.blend = null
        this.setMode(blend.next)
      }
    } else if (this.entry) {
      const duration = 6500
      this.entry.elapsed += delta
      this.current = this.entry.path.sample(Math.min(1, this.entry.elapsed / duration))
      // The launch coordinator can remove the approach even mid-shot. If the
      // path finishes first, the final pose waits for the real handoff.
      if (this.entry.elapsed >= duration) this.entry = null
    } else if (this.mode === 'overview' && this.ready && !this.reduced) {
      this.idleTime += delta / 1000
      this.current = overviewPose(this.idleTime)
    }
  }

  private tick = (now: number) => {
    this.frame = 0
    if (!this.enabled || this.stopped) return
    const animating = this.blend || this.entry
    const interval = animating || this.mode === 'explore' ? 15 : 31
    if (this.pending || (this.lastDraw && now - this.lastDraw < interval)) {
      this.wake()
      return
    }
    const delta = this.lastDraw ? Math.min(now - this.lastDraw, 80) : 0
    if (!this.ready) {
      this.startupElapsed += delta
      if (this.startupElapsed >= 10_000) {
        this.fail('Live terrain took too long to start. Showing Minecraft screenshot artwork.')
        return
      }
    }
    this.advance(delta)
    this.lastDraw = now
    this.dirty = false
    const { width, height } = this.element.getBoundingClientRect()
    const scale = Math.min(devicePixelRatio, this.scaleLimit, 4096 / Math.max(width, height, 1))
    this.pending = true
    void invoke<FrameFeedback>('hero_frame', {
      eye: this.current.eye.toArray(), target: this.current.target.toArray(), fov: this.current.fov,
      width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)),
      grade: this.grade, quality: this.quality, animate: !this.reduced,
    }).then(({ sample, fault, pending_tiles }) => {
      if (this.stopped) return
      if (fault) return this.fail(fault)
      this.pendingTiles = pending_tiles
      if (sample) {
        const previous = this.lastSample
        if (previous?.fps !== sample.fps || previous?.submitMs !== sample.submitMs || previous?.triangles !== sample.triangles) {
          this.callbacks.sample(sample)
          this.lastSample = sample
        }
        if (!this.ready) {
          this.ready = true
          this.callbacks.ready()
        }
      }
    }, (error) => {
      if (this.stopped) return
      console.error('Project Lattice could not present its native terrain', error)
      this.fail('Live terrain is unavailable. Showing Minecraft screenshot artwork.')
    }).finally(() => {
      this.pending = false
      if (this.dirty || this.pendingTiles || !this.ready || this.blend || this.entry || (this.mode === 'overview' && !this.reduced)) this.wake()
    })
  }

  private fail(message: string) {
    if (this.stopped) return
    this.dispose()
    this.callbacks.fault(message)
  }
}
