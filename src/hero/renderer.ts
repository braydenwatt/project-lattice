import {
  Color, MathUtils, PerspectiveCamera, Vector2, Vector3, WebGLRenderer,
} from 'three'
import { OrbitControls } from 'three/addons/controls/OrbitControls.js'
import { Map as BlueMap } from './vendor/js/map/Map.js'
import type { BlueTile, BlueTiles } from './vendor/js/map/Map.js'
import { HIRES_FRAGMENT_SHADER } from './vendor/js/map/hires/HiresFragmentShader.js'
import { HIRES_VERTEX_SHADER } from './vendor/js/map/hires/HiresVertexShader.js'
import { LOWRES_FRAGMENT_SHADER } from './vendor/js/map/lowres/LowresFragmentShader.js'
import { LOWRES_VERTEX_SHADER } from './vendor/js/map/lowres/LowresVertexShader.js'
import { pathFromCoords } from './vendor/js/util/Utils.js'
import { atmosphere, createSky, hazeColor } from './atmosphere'
import { blendPose, overviewPose, planEntry, SimulatedEntryProgress } from './camera'
import type { Entry, EntryProgress, HeroMode, Pose } from './camera'
import { Clearance, WORLD_ROOT } from './snapshot'
import type { Snapshot } from './snapshot'

export interface Sample {
  readyMs: number
  fps: number
  submitMs: number
  triangles: number
}

interface Callbacks {
  ready: () => void
  mode: (mode: HeroMode, notice?: string) => void
  sample: (sample: Sample) => void
  fault: (message: string) => void
}

const FOCUS = new Vector3(526, 78, -283)
const DETAIL_RADIUS = 176

export class LivingRenderer {
  private readonly renderer: WebGLRenderer
  private readonly camera = new PerspectiveCamera(55, 1, 0.09, 515)
  private readonly skyCamera = new PerspectiveCamera(55, 1, 0.1, 425)
  private readonly sky = createSky()
  private readonly orbit: OrbitControls
  private readonly events = new EventTarget()
  private readonly map: BlueMap
  private readonly abort = new AbortController()
  private readonly resize: ResizeObserver
  private readonly uniforms = {
    distance: { value: 110 },
    ambientLight: { value: 0.21 },
    sunlightStrength: { value: 0.97 },
    skyColor: { value: hazeColor },
    voidColor: { value: new Color().copy(hazeColor) },
    hazeColor: { value: hazeColor },
    chunkBorders: { value: false },
    hiresTileMap: {
      value: {
        map: null as import('three').Texture | null,
        size: 256,
        scale: new Vector2(),
        translate: new Vector2(),
        pos: new Vector2(),
      },
    },
  }

  private clearance: Clearance | null = null
  private current = overviewPose(0)
  private mode: HeroMode = 'overview'
  private ready = false
  private loaded = false
  private stopped = false
  private disposed = false
  private enabled = true
  private reduce = false
  private shouldDraw = true
  private frame = 0
  private lastDraw = 0
  private idleTime = 0
  private cameraBlend: { from: Pose; to: Pose; elapsed: number; duration: number; next: HeroMode } | null = null
  private entry: { plan: Entry; progress: EntryProgress } | null = null
  private readonly center = new Vector2(Infinity, Infinity)
  private readonly pendingDetail = new Set<string>()
  private readonly started = performance.now()
  private readyMs = 0
  private sampleTime = 0
  private sampleDraws = 0
  private submitTotal = 0
  private startupTimeout = 0

  constructor(private readonly canvas: HTMLCanvasElement, private readonly snapshot: Snapshot, private readonly callbacks: Callbacks) {
    this.renderer = new WebGLRenderer({
      canvas,
      antialias: true,
      powerPreference: 'high-performance',
      logarithmicDepthBuffer: true,
    })
    this.renderer.autoClear = false
    this.renderer.info.autoReset = false
    // BlueMap's ShaderMaterials write display values directly. The cinematic shader grades
    // the baked color in linear space and returns display sRGB exactly once.

    this.orbit = new OrbitControls(this.camera, canvas)
    this.orbit.enabled = false
    this.orbit.enableDamping = true
    this.orbit.dampingFactor = 0.12
    this.orbit.minDistance = 14
    this.orbit.maxDistance = 185
    this.orbit.minPolarAngle = 0.16
    this.orbit.maxPolarAngle = Math.PI * 0.49
    this.orbit.maxTargetRadius = 140
    this.orbit.cursor.copy(FOCUS)
    this.orbit.addEventListener('change', this.invalidate)
    this.orbit.listenToKeyEvents(canvas)

    this.map = new BlueMap('overworld', WORLD_ROOT, WORLD_ROOT, async () => {}, this.events, true)
    this.events.addEventListener('bluemapMapTileLoaded', this.tileLoaded)
    this.events.addEventListener('bluemapMapTileUnloaded', this.invalidate)
    this.canvas.addEventListener('webglcontextlost', this.contextLost)
    this.resize = new ResizeObserver(this.handleResize)
    this.resize.observe(canvas)
    this.handleResize()

    this.watchStartup()
    void this.load()
  }

  private watchStartup() {
    window.clearTimeout(this.startupTimeout)
    if (!this.ready && this.enabled && !this.stopped) {
      this.startupTimeout = window.setTimeout(() => {
        if (!this.ready && !this.disposed) this.fail('The terrain did not finish loading. Screenshot artwork is available.')
      }, 18000)
    }
  }

  private async load() {
    try {
      this.clearance = await Clearance.load(this.snapshot, this.abort.signal)
      if (this.disposed || this.stopped) return
      await this.map.load(
        HIRES_VERTEX_SHADER, atmosphere(HIRES_FRAGMENT_SHADER, true),
        LOWRES_VERTEX_SHADER, atmosphere(LOWRES_FRAGMENT_SHADER, false),
        this.uniforms,
      )
      if (this.disposed || this.stopped) {
        this.map.dispose()
        return
      }

      this.loaded = true
      const available = new Set(this.snapshot.tiles)
      const detailTilePath = (x: number, z: number) => `tiles/0/${pathFromCoords(x, z)}.prbm.gz`
      this.limitRequests(this.map.hiresTileManager, detailTilePath, available)
      this.map.lowresTileManager.forEach((manager, i) => {
        this.limitRequests(manager, (x, z) => `tiles/${i + 1}/${pathFromCoords(x, z)}.png`, available)
      })

      const { hires } = this.map.data
      const startX = Math.floor((FOCUS.x - hires.translate.x) / hires.tileSize.x)
      const startZ = Math.floor((FOCUS.z - hires.translate.z) / hires.tileSize.z)
      const radiusX = Math.floor(DETAIL_RADIUS / hires.tileSize.x)
      const radiusZ = Math.floor(DETAIL_RADIUS / hires.tileSize.z)
      for (let x = startX - radiusX; x <= startX + radiusX; x++) {
        for (let z = startZ - radiusZ; z <= startZ + radiusZ; z++) {
          if (available.has(detailTilePath(x, z))) this.pendingDetail.add(`${x}:${z}`)
        }
      }
      if (!this.pendingDetail.size) throw new Error('No detailed settlement tiles are bundled.')
      const uniform = this.uniforms.hiresTileMap.value
      uniform.map = this.map.hiresTileManager.tileMap.texture
      const tileImage = uniform.map.image as { width: number }
      uniform.size = tileImage.width
      uniform.scale.set(hires.tileSize.x, hires.tileSize.z)
      uniform.translate.set(hires.translate.x, hires.translate.z)
      if (this.enabled) this.stream(FOCUS, true)
      this.invalidate()
    } catch (error) {
      if (this.disposed || this.abort.signal.aborted) return
      console.error('Project Lattice could not initialize BlueMap', error)
      this.fail('The local terrain could not be loaded. Showing Minecraft screenshot artwork.')
    }
  }

  private limitRequests(manager: BlueTiles, key: (x: number, z: number) => string, available: Set<string>) {
    const load = manager.tileLoader.load.bind(manager.tileLoader)
    manager.tileLoader.load = (x, z, cancelled, force) =>
      available.has(key(x, z)) ? load(x, z, cancelled, force) : Promise.reject(new Error('Outside the local tile set'))
  }

  private tileLoaded = (event: Event) => {
    const { layer, tile } = (event as CustomEvent<{ layer: string; tile: BlueTile }>).detail
    if (!this.ready && layer === 'hires' && this.pendingDetail.delete(`${tile.x}:${tile.z}`)) {
      if (this.pendingDetail.size === 0) {
        this.ready = true
        this.readyMs = performance.now() - this.started
        this.sampleTime = performance.now()
        window.clearTimeout(this.startupTimeout)
        this.callbacks.sample({ readyMs: this.readyMs, fps: 0, submitMs: 0, triangles: 0 })
        this.callbacks.ready()
      }
    }
    this.invalidate()
  }

  private handleResize = () => {
    const width = this.canvas.clientWidth
    const height = this.canvas.clientHeight
    if (!width || !height) return
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 1.16))
    this.renderer.setSize(width, height, false)
    this.camera.aspect = width / height
    this.skyCamera.aspect = this.camera.aspect
    this.invalidate()
  }

  private contextLost = (event: Event) => {
    event.preventDefault()
    this.fail('The graphics context was lost. Showing Minecraft screenshot artwork.')
  }

  private fail(message: string) {
    if (this.stopped) return
    this.stopped = true
    this.orbit.enabled = false
    if (this.frame) cancelAnimationFrame(this.frame)
    this.frame = 0
    this.map.dispose()
    window.clearTimeout(this.startupTimeout)
    this.callbacks.fault(message)
  }

  setEnabled(enabled: boolean) {
    if (this.enabled === enabled) return
    this.enabled = enabled
    this.watchStartup()
    this.orbit.enabled = enabled && this.mode === 'explore'
    this.lastDraw = 0
    this.sampleTime = 0
    this.sampleDraws = 0
    this.submitTotal = 0
    if (!enabled) {
      if (this.frame) cancelAnimationFrame(this.frame)
      this.frame = 0
    } else {
      if (this.loaded && !this.ready) this.stream(FOCUS, true)
      this.invalidate()
    }
  }

  setReducedMotion(reduce: boolean) {
    this.reduce = reduce
    if (reduce && this.mode === 'overview') {
      this.idleTime = 0
      this.current = overviewPose(0)
    }
    if (reduce && this.mode === 'entering') this.returnToOverview()
    this.invalidate()
  }

  explore() {
    if (!this.ready || this.mode !== 'overview') return
    this.cameraBlend = null
    this.orbit.target.copy(this.current.target)
    this.setCamera(this.current)
    this.orbit.update()
    this.setMode('explore')
  }

  resetExplore() {
    if (this.mode !== 'explore') return
    this.orbit.enabled = false
    this.orbit.enableDamping = false
    this.orbit.update()
    this.orbit.enableDamping = true
    this.cameraBlend = { from: this.current, to: overviewPose(0), elapsed: 0, duration: this.reduce ? 0 : 650, next: 'explore' }
    this.invalidate()
  }

  returnToOverview() {
    if (this.mode === 'overview' || this.mode === 'returning') return
    this.entry = null
    this.idleTime = 0
    this.cameraBlend = { from: this.current, to: overviewPose(0), elapsed: 0, duration: this.reduce ? 0 : 1050, next: 'overview' }
    this.setMode('returning')
  }

  play(progress?: EntryProgress) {
    if (!this.ready || !this.clearance || this.mode !== 'overview') return
    const plan = planEntry(this.current, this.snapshot, this.clearance)
    if (this.reduce && !progress) {
      this.current = plan.sample(1)
      this.setMode('ready', plan.description)
      return
    }
    this.entry = { plan, progress: progress ?? new SimulatedEntryProgress() }
    this.setMode('entering')
  }

  private setMode(mode: HeroMode, notice?: string) {
    this.mode = mode
    this.orbit.enabled = mode === 'explore' && this.enabled && this.cameraBlend === null
    this.callbacks.mode(mode, notice)
    this.invalidate()
  }

  private invalidate = () => {
    this.shouldDraw = true
    this.wake()
  }

  private wake() {
    if (!this.enabled || this.stopped || this.disposed || this.frame) return
    this.frame = requestAnimationFrame(this.tick)
  }

  private stream(target: Vector3, force = false) {
    if (!force && this.center.distanceToSquared(new Vector2(target.x, target.z)) < 31 ** 2) return
    this.center.set(target.x, target.z)
    this.map.loadMapArea(target.x, target.z, DETAIL_RADIUS, 510)
  }

  private updateCamera(delta: number) {
    if (this.cameraBlend) {
      const blend = this.cameraBlend
      blend.elapsed += delta
      const t = blend.duration ? Math.min(blend.elapsed / blend.duration, 1) : 1
      this.current = blendPose(blend.from, blend.to, t)
      this.clearance?.fit(this.current.eye, 1.25)
      if (t === 1) {
        this.cameraBlend = null
        if (blend.next === 'explore') {
          this.orbit.target.copy(blend.to.target)
          this.setCamera(blend.to)
          this.orbit.update()
        }
        this.setMode(blend.next)
      }
    } else if (this.entry) {
      const { progress, ready } = this.entry.progress.tick(delta)
      this.current = this.entry.plan.sample(MathUtils.clamp(progress, 0, 1))
      if (ready) {
        const description = this.entry.plan.description
        this.entry = null
        this.setMode('ready', description)
      }
    } else if (this.mode === 'explore') {
      this.orbit.update()
      const { position, fov } = this.camera
      const eye = this.clearance?.fit(position.clone(), 1.4) ?? position.clone()
      this.current = { eye, target: this.orbit.target.clone(), fov }
    } else if (this.mode === 'overview' && !this.reduce && this.ready) {
      this.idleTime += delta / 1000
      this.current = overviewPose(this.idleTime)
    }
  }

  private setCamera(pose: Pose) {
    this.camera.position.copy(pose.eye)
    this.camera.fov = pose.fov
    this.camera.lookAt(pose.target)
    this.camera.updateProjectionMatrix()
    this.skyCamera.quaternion.copy(this.camera.quaternion)
    this.skyCamera.fov = pose.fov
    this.skyCamera.updateProjectionMatrix()
  }

  private tick = (now: number) => {
    this.frame = 0
    if (!this.enabled || this.stopped || this.disposed) return
    const fast = this.mode === 'explore' || this.mode === 'entering' || this.cameraBlend !== null
    const interval = fast ? 15 : 31
    if (this.lastDraw && now - this.lastDraw < interval) {
      this.wake()
      return
    }
    const delta = this.lastDraw ? Math.min(now - this.lastDraw, 80) : 0
    this.lastDraw = now
    this.shouldDraw = false

    if (this.loaded && this.ready) {
      this.updateCamera(delta)
      this.setCamera(this.current)
      this.stream(this.mode === 'explore' ? this.current.target : FOCUS)
      if (!this.reduce) this.map.animations.forEach(animation => animation.step(delta))
      const started = performance.now()
      this.render()
      this.recordSample(now, performance.now() - started)
    }
    if (this.shouldDraw || (this.loaded && (fast || (!this.reduce && this.ready && this.mode === 'overview')))) this.wake()
  }

  private render() {
    const { renderer, camera } = this
    this.uniforms.distance.value = this.current.eye.distanceTo(this.current.target)
    this.uniforms.hiresTileMap.value.pos.copy(this.map.hiresTileManager.centerTile)
    renderer.info.reset()
    renderer.clear()
    renderer.render(this.sky.scene, this.skyCamera)
    renderer.clearDepth()

    // At this bounded radius the first low-detail layer supplies the distant surface.
    // The shader hides it wherever the high-detail mesh has arrived.
    const low = this.map.lowresTileManager[0]
    if (low) renderer.render(low.sceneParent, camera)
    renderer.render(this.map.hiresTileManager.sceneParent, camera)
  }

  private recordSample(now: number, submit: number) {
    if (!this.ready) return
    if (!this.sampleTime) this.sampleTime = now
    this.sampleDraws++
    this.submitTotal += submit
    const elapsed = now - this.sampleTime
    if (elapsed < 1600) return
    this.callbacks.sample({
      readyMs: this.readyMs,
      fps: (this.sampleDraws - 1) * 1000 / elapsed,
      submitMs: this.submitTotal / this.sampleDraws,
      triangles: this.renderer.info.render.triangles,
    })
    this.sampleDraws = 0
    this.sampleTime = 0
    this.submitTotal = 0
  }

  dispose() {
    this.disposed = true
    this.abort.abort()
    if (this.frame) cancelAnimationFrame(this.frame)
    window.clearTimeout(this.startupTimeout)
    this.events.removeEventListener('bluemapMapTileLoaded', this.tileLoaded)
    this.events.removeEventListener('bluemapMapTileUnloaded', this.invalidate)
    this.canvas.removeEventListener('webglcontextlost', this.contextLost)
    this.resize.disconnect()
    this.orbit.dispose()
    this.map.dispose()
    this.sky.dispose()
    this.renderer.dispose()
  }
}
