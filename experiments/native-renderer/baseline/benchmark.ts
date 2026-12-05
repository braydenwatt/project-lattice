import { Vector3 } from 'three'
import type { WebGLRenderer } from 'three'
import { LivingRenderer } from '../../../src/hero/renderer'
import { loadSnapshot } from '../../../src/hero/snapshot'
import { overviewPose } from '../../../src/hero/camera'
import type { Pose } from '../../../src/hero/camera'

interface RenderProbe {
  current: Pose
  render(): void
  setCamera(pose: Pose): void
  renderer: WebGLRenderer
}

const parameters = new URLSearchParams(location.search)
const canvas = document.querySelector('canvas')!
const camera = parameters.get('camera') === 'waterfront'
  ? { eye: new Vector3(483, 102, -316), target: new Vector3(537, 75, -284), fov: 58 }
  : overviewPose(0)
const frames = Number(parameters.get('frames') || '150')
const interval = 1000 / Number(parameters.get('hz') || '30')

const host = (window as unknown as { webkit: { messageHandlers: { metrics: { postMessage(data: unknown): void } } } }).webkit
const send = (data: object) => host.messageHandlers.metrics.postMessage(data)
const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, Math.max(0, ms)))

function stats(samples: number[]) {
  if (!samples.length) return null
  const sorted = [...samples].sort((a, b) => a - b)
  return {
    p50: sorted[Math.round((sorted.length - 1) * .5)],
    p95: sorted[Math.round((sorted.length - 1) * .95)],
    mean: sorted.reduce((sum, x) => sum + x, 0) / sorted.length,
  }
}

async function benchmark() {
  const snapshot = await loadSnapshot(new AbortController().signal)
  Object.defineProperty(window, 'devicePixelRatio', { value: 1 })
  let engine: LivingRenderer
  const created = performance.now()
  const ready = new Promise<void>((resolve, reject) => {
    engine = new LivingRenderer(canvas, snapshot, {
      ready: resolve, mode: () => {}, sample: () => {}, fault: (message) => reject(new Error(message)),
    })
    engine.setReducedMotion(true)
  })
  await ready
  const renderer = engine! as unknown as RenderProbe
  engine!.setEnabled(false)

  const gl = renderer.renderer.getContext() as WebGL2RenderingContext
  if (!(gl instanceof WebGL2RenderingContext) || canvas.width !== 1240 || canvas.height !== 710) {
    throw new Error(`Unexpected WebKit target ${canvas.width} × ${canvas.height}`)
  }
  renderer.current = camera
  renderer.setCamera(camera)
  renderer.render()
  gl.finish()
  const first = performance.now()
  send({ phase: 'first_frame', init_to_first_frame_ms: first - created, canvas: [canvas.width, canvas.height], msaa: gl.getParameter(gl.SAMPLES) })
  await wait(750)
  for (let warm = 0; warm < 6; warm++) renderer.render()
  gl.finish()
  send({ phase: 'snapshot', png: canvas.toDataURL('image/png').split(',')[1] })
  const ext = gl.getExtension('EXT_disjoint_timer_query_webgl2')
  const loss = gl.getExtension('WEBGL_lose_context')
  const queries: WebGLQuery[] = []
  const pendingFences: { at: number; fence: WebGLSync }[] = []
  const fenceMs: number[] = []
  const submitMs: number[] = []
  function drainFences() {
    while (pendingFences.length > 0) {
      const item = pendingFences[0]
      const state = gl.clientWaitSync(item.fence, 0, 0)
      if (state === gl.TIMEOUT_EXPIRED) break
      if (state !== gl.WAIT_FAILED) fenceMs.push(performance.now() - item.at)
      gl.deleteSync(item.fence)
      pendingFences.shift()
    }
  }

  send({ phase: 'before_benchmark' })
  const started = performance.now()
  const fenceTimer = window.setInterval(drainFences, 2)
  for (let frame = 0; frame < frames; frame++) {
    const query = ext && gl.createQuery()
    if (ext && query) {
      gl.beginQuery(ext.TIME_ELAPSED_EXT, query)
      queries.push(query)
    }

    const submission = performance.now()
    renderer.render()
    if (ext && query) gl.endQuery(ext.TIME_ELAPSED_EXT)
    const fence = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0)
    if (fence) pendingFences.push({ at: submission, fence })
    gl.flush()
    submitMs.push(performance.now() - submission)
    await wait(started + (frame + 1) * interval - performance.now())
  }
  gl.finish()
  drainFences()
  clearInterval(fenceTimer)
  const duration = performance.now() - started
  send({ phase: 'after_benchmark' })
  const gpuMs: number[] = []
  if (ext && !gl.getParameter(ext.GPU_DISJOINT_EXT)) {
    for (const query of queries) {
      if (gl.getQueryParameter(query, gl.QUERY_RESULT_AVAILABLE)) gpuMs.push(gl.getQueryParameter(query, gl.QUERY_RESULT) / 1e6)
      gl.deleteQuery(query)
    }
  }
  send({
    phase: 'frames', duration_ms: duration, timer_query_available: Boolean(ext), gpu_ms: stats(gpuMs),
    submit_cpu_wall_ms: stats(submitMs), completion_fence_wall_ms: stats(fenceMs),
    gl_draw_calls: renderer.renderer.info.render.calls, triangles_submitted: renderer.renderer.info.render.triangles,
  })

  engine!.dispose()
  await wait(1500)
  send({ phase: 'after_dispose_1500ms' })
  if (!parameters.has('skipContextLoss')) {
    loss?.loseContext()
    await wait(1500)
    send({ phase: 'after_context_loss_1500ms', context_loss_available: Boolean(loss) })
  }
  send({ phase: 'close_view' })
}

benchmark().catch((error) => send({ phase: 'error', message: String(error) }))
