import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { MotionConfig, motion, useReducedMotion } from 'motion/react'
import {
  ArrowLeft, Box, CalendarDays, ChevronLeft, ChevronRight, Compass,
  Images, Play, RotateCcw, Settings, X,
} from 'lucide-react'
import { NativeHero } from './hero/native'
import type { Sample, Treatment, TerrainQuality } from './hero/native'
import type { HeroMode } from './hero/camera'
import { Clearance, loadSnapshot } from './hero/snapshot'
import type { Snapshot } from './hero/snapshot'
import { artwork, photos } from './worlds'
import './style.css'
import './cinematic.css'

type DialogView = 'gallery' | 'settings' | 'launch' | 'preview'

const dialogTitle: Record<DialogView, string> = {
  gallery: 'Recent screenshots',
  settings: 'Settings',
  preview: 'Simulated world entry',
  launch: 'Minecraft',
}

const qualities: Record<TerrainQuality, string> = {
  hybrid: 'Hybrid',
  cinematic: 'Cinematic',
  standard: 'Standard',
  surface: 'Material-aware',
  voxel: 'Voxel preview',
}

function readQuality(): TerrainQuality {
  try {
    const value = localStorage.getItem('strata.terrainQuality')
    if (value && Object.hasOwn(qualities, value)) return value as TerrainQuality
  } catch { /* Use the default when preferences are unavailable. */ }
  return 'hybrid'
}

type LaunchPhase = 'idle' | 'preparing' | 'signing_in' | 'initializing' | 'running' | 'world_ready' | 'world_load_failed' | 'exited' | 'cancelled' | 'failed'
interface LaunchStatus {
  phase: LaunchPhase
  message: string
  gameLog: string | null
  diagnostics: string | null
  crashReports: string | null
  signIn: { userCode: string; verificationUri: string } | null
  cancelRequested: boolean
}

const idleLaunch: LaunchStatus = {
  phase: 'idle', message: '', gameLog: null, diagnostics: null, crashReports: null, signIn: null, cancelRequested: false,
}

function readSetting(name: string) {
  try { return localStorage.getItem(`strata.${name}`) === 'true' } catch { return false }
}

function writeSetting(name: string, value: boolean) {
  try { localStorage.setItem(`strata.${name}`, String(value)) } catch { /* Preference remains available for this session. */ }
}

function Dialog({ view, close, children }: { view: DialogView | null; close: () => void; children: ReactNode }) {
  const element = useRef<HTMLDialogElement>(null)

  useLayoutEffect(() => {
    const dialog = element.current
    if (view && !dialog?.open) dialog?.showModal()
    if (!view && dialog?.open) dialog.close()
  }, [view])

  return (
    <dialog
      ref={element}
      className="dialog"
      data-view={view ?? undefined}
      aria-labelledby="dialog-title"
      onCancel={(event) => { event.preventDefault(); close() }}
      onClick={(event) => { if (event.target === event.currentTarget) close() }}
    >
      <div className="dialog-surface">
        <header className="dialog-header">
          <h2 id="dialog-title">{view && dialogTitle[view]}</h2>
          <button type="button" className="icon-button" aria-label="Close dialog" onClick={close}><X /></button>
        </header>
        {children}
      </div>
    </dialog>
  )
}

function WorldDetails({ snapshot }: { snapshot: Snapshot | null }) {
  const gameMode = snapshot && ['Survival', 'Creative', 'Adventure', 'Spectator'][snapshot.gameType]
  const day = snapshot && new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', year: 'numeric' })
    .format(new Date(snapshot.lastPlayed))

  return (
    <>
      <div className="world-kind"><Box /> Java Edition{gameMode && <><span>·</span>{gameMode}</>}</div>
      <h1>Forever World</h1>
      {snapshot && <ul className="world-meta" aria-label="Saved world details">
        <li>Minecraft {snapshot.minecraft}</li>
        <li><CalendarDays /> Last played {day}</li>
      </ul>}
    </>
  )
}

function App() {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null)
  const [mode, setMode] = useState<HeroMode>('overview')
  const [dialog, setDialog] = useState<DialogView | null>(null)
  const [quality, setQuality] = useState(readQuality)
  const [mainMenu, setMainMenu] = useState(() => readSetting('launchToMainMenu'))
  const [launch, setLaunch] = useState(idleLaunch)
  const [server, setServer] = useState('')
  const cinematicActive = launch.phase === 'initializing'
  const gameVisible = ['running', 'world_ready', 'world_load_failed'].includes(launch.phase)
  const canCancel = ['preparing', 'signing_in', 'initializing'].includes(launch.phase)
  const launchBusy = canCancel || gameVisible
  const [photoIndex, setPhotoIndex] = useState(0)
  const [sceneReady, setSceneReady] = useState(false)
  const [staticArt, setStaticArt] = useState(() => readSetting('staticArtwork'))
  const [initializeScene, setInitializeScene] = useState(!staticArt)
  const [reduceMotion, setReduceMotion] = useState(() => readSetting('reduceMotion'))
  const [active, setActive] = useState(!document.hidden)
  const [status, setStatus] = useState('')
  const [review, setReview] = useState<[Treatment, Treatment] | null | undefined>(undefined)
  const [grade, mask] = review ?? ['amber', 'amber']
  const [sample, setSample] = useState<Sample | null>(null)
  const terrain = useRef<HTMLDivElement>(null)
  const engine = useRef<NativeHero | null>(null)
  const drag = useRef<{ kind: 'orbit' | 'pan'; x: number; y: number } | null>(null)
  const cancelFocus = useRef<HTMLButtonElement>(null)
  const overviewFocus = useRef<HTMLButtonElement | null>(null)
  const terrainFocused = useRef(false)
  const systemReducedMotion = useReducedMotion()
  const reduced = Boolean(review) || reduceMotion || Boolean(systemReducedMotion)
  const pause = (!active && !cinematicActive) || Boolean(dialog) || staticArt || gameVisible
  const latest = useRef({ pause, reduced })
  latest.current = { pause, reduced }
  const visibleScene = sceneReady && !staticArt && !gameVisible
  const overview = mode === 'overview'
  const photo = photos[photoIndex]

  useEffect(() => {
    const abort = new AbortController()
    loadSnapshot(abort.signal).then(setSnapshot, (error) => {
      if (abort.signal.aborted) return
      console.error('Project Lattice could not read the local terrain snapshot', error)
      setStatus('Local terrain is unavailable. Showing Minecraft screenshot artwork.')
    })
    return () => abort.abort()
  }, [])

  useEffect(() => {
    if (!isTauri()) { setReview(null); return }
    let current = true
    void invoke<[Treatment, Treatment] | null>('hero_review').then(
      (value) => { if (current) setReview(value) },
      () => { if (current) setReview(null) },
    )
    return () => { current = false }
  }, [])

  useEffect(() => {
    if (!isTauri() || !initializeScene || !snapshot || !terrain.current || review === undefined || gameVisible) return
    setSceneReady(false)
    setSample(null)
    const abort = new AbortController()
    void Clearance.load(snapshot, abort.signal).then((clearance) => {
      if (abort.signal.aborted || !terrain.current) return
      engine.current = new NativeHero(terrain.current, snapshot, clearance, grade, quality, {
        ready: () => setSceneReady(true),
        mode: setMode,
        fault: (message) => {
          setSceneReady(false)
          setMode('overview')
          setStatus(message)
        },
        sample: setSample,
      }, review ? 1.16 : 1.5)
      engine.current.setReducedMotion(latest.current.reduced)
      engine.current.setEnabled(!latest.current.pause)
    }).catch((error) => {
      if (abort.signal.aborted) return
      console.error('Project Lattice could not start its native terrain', error)
      setStatus('Live terrain is unavailable. Showing Minecraft screenshot artwork.')
    })

    return () => {
      abort.abort()
      engine.current?.dispose()
      engine.current = null
    }
  }, [snapshot, initializeScene, review, grade, quality, gameVisible])

  useEffect(() => {
    const element = terrain.current
    function zoom(event: WheelEvent) {
      if (mode !== 'explore') return
      event.preventDefault()
      engine.current?.zoom(event.deltaY * (event.deltaMode === 1 ? 16 : 1))
    }
    element?.addEventListener('wheel', zoom, { passive: false })
    return () => element?.removeEventListener('wheel', zoom)
  }, [mode])

  useEffect(() => {
    let cleanedUp = false
    let focused = true
    let unlisten: (() => void) | undefined
    const update = () => setActive(focused && !document.hidden)
    const blur = () => { focused = false; update() }
    const focus = () => { focused = true; update() }
    if (isTauri()) {
      void getCurrentWindow().onFocusChanged(({ payload }) => {
        focused = payload
        update()
      }).then((remove) => {
        if (cleanedUp) remove()
        else unlisten = remove
      }).catch(() => { /* DOM focus and visibility events remain active. */ })
    }
    window.addEventListener('blur', blur)
    window.addEventListener('focus', focus)
    document.addEventListener('visibilitychange', update)
    return () => {
      cleanedUp = true
      unlisten?.()
      window.removeEventListener('blur', blur)
      window.removeEventListener('focus', focus)
      document.removeEventListener('visibilitychange', update)
    }
  }, [])

  useEffect(() => { if (!staticArt) setInitializeScene(true) }, [staticArt])
  useEffect(() => { engine.current?.setEnabled(!pause) }, [pause])
  useEffect(() => { engine.current?.setReducedMotion(reduced) }, [reduced])
  useEffect(() => {
    if (mode === 'explore' && !terrainFocused.current) {
      terrain.current?.focus({ preventScroll: true })
      terrainFocused.current = true
    }
    if (mode === 'entering') cancelFocus.current?.focus({ preventScroll: true })
    if (mode === 'overview') {
      overviewFocus.current?.focus({ preventScroll: true })
      overviewFocus.current = null
      terrainFocused.current = false
    }
  }, [mode])

  useEffect(() => {
    function handleKey(event: KeyboardEvent) {
      if (dialog === 'gallery' && (event.key === 'ArrowLeft' || event.key === 'ArrowRight')) {
        event.preventDefault()
        galleryStep(event.key === 'ArrowRight' ? 1 : -1)
      }
      if (!dialog && !overview && event.key === 'Escape') {
        event.preventDefault()
        if (cinematicActive) {
          void invoke<LaunchStatus>('launch_cancel').then(setLaunch)
        } else {
          engine.current?.returnToOverview()
        }
      }
    }
    window.addEventListener('keydown', handleKey)
    return () => window.removeEventListener('keydown', handleKey)
  }, [dialog, overview, cinematicActive])

  useEffect(() => {
    if (!isTauri() || !launchBusy) return
    let mounted = true
    const timer = window.setInterval(() => {
      void invoke<LaunchStatus>('launch_status').then((next) => {
        if (!mounted) return
        setLaunch(next)
        if (next.phase === 'exited' || next.phase === 'cancelled'
          || next.phase === 'running' || next.phase === 'world_ready' || next.phase === 'world_load_failed') {
          setDialog((view) => view === 'launch' ? null : view)
        } else if (next.phase === 'failed') {
          setDialog('launch')
        }
      }).catch(() => {})
    }, 140)
    return () => { mounted = false; clearInterval(timer) }
  }, [launchBusy])

  useEffect(() => {
    if (!cinematicActive) return
    if (visibleScene && !reduced) {
      setDialog((view) => view === 'launch' ? null : view)
      engine.current?.beginLaunchApproach()
    }
  }, [cinematicActive, visibleScene, reduced])

  useEffect(() => {
    if (cinematicActive) return
    if (mode === 'entering' && !gameVisible) {
      engine.current?.returnToOverview()
    } else if (gameVisible) {
      setMode('overview')
    }
  }, [cinematicActive, mode, gameVisible])

  async function play() {
    if (launchBusy) { setDialog('launch'); return }
    if (!isTauri()) { setDialog('preview'); return }
    setDialog('launch')
    try {
      setLaunch(await invoke<LaunchStatus>('launch_start', { quick: !mainMenu, server: mainMenu ? null : (server.trim() || null) }))
    } catch (error) {
      setLaunch({ ...idleLaunch, phase: 'failed', message: String(error) })
    }
  }

  function galleryStep(offset: number) {
    setPhotoIndex((index) => (index + photos.length + offset) % photos.length)
  }

  function showGallery(index = 0) {
    setPhotoIndex(index)
    setDialog('gallery')
  }

  return (
    <MotionConfig reducedMotion={reduceMotion ? 'always' : 'user'}>
      <div className="shell" data-mode={mode} data-ui={mask} data-reduce-motion={reduced}>
        <motion.div
          className="artwork"
          aria-hidden="true"
          initial={false}
          animate={{ opacity: visibleScene ? 0 : 1 }}
          transition={{ duration: reduced ? 0 : 0.62 }}
        />
        <div
          ref={terrain}
          className="terrain-input"
          tabIndex={mode === 'explore' ? 0 : -1}
          aria-hidden={mode !== 'explore'}
          aria-label="Forever World terrain. Drag to orbit, use arrow keys to pan, or scroll to zoom."
          onContextMenu={(event) => event.preventDefault()}
          onPointerDown={(event) => {
            if (event.button !== 0 && event.button !== 2) return
            event.currentTarget.setPointerCapture(event.pointerId)
            drag.current = { kind: event.button === 2 ? 'pan' : 'orbit', x: event.clientX, y: event.clientY }
          }}
          onPointerMove={(event) => {
            const before = drag.current
            if (!before) return
            engine.current?.move(before.kind, event.clientX - before.x, event.clientY - before.y)
            before.x = event.clientX
            before.y = event.clientY
          }}
          onLostPointerCapture={() => { drag.current = null }}
          onKeyDown={(event) => {
            const steps: Record<string, [number, number]> = {
              ArrowLeft: [30, 0], ArrowRight: [-30, 0], ArrowUp: [0, -30], ArrowDown: [0, 30],
            }
            const step = steps[event.key]
            if (!step) return
            event.preventDefault()
            engine.current?.move('pan', ...step)
          }}
        />
        <div className={`color-wash ${visibleScene ? '' : 'static-wash'}`} aria-hidden="true" />
        <div className="window-drag" data-tauri-drag-region />

        <motion.div
          className="overview"
          initial={false}
          animate={{ opacity: overview ? 1 : 0, y: overview || reduced ? 0 : 9 }}
          transition={{ duration: reduced ? 0 : 0.36 }}
          inert={!overview}
          aria-hidden={!overview}
        >
          <aside className="sidebar" aria-label="Library">
            <div className="brand"><Box aria-hidden="true" /><span>Project Lattice</span></div>
            <div className="library">
              <h2>Your Worlds</h2>
              <div className="world-link" aria-current="page">
                <img src={artwork('gate')} alt="" />
                <strong>Forever World</strong>
              </div>
            </div>
            <button type="button" className="settings" onClick={() => setDialog('settings')}>
              <span className="settings-icon"><Settings /></span><span>Settings</span>
            </button>
          </aside>

          <main className="overview-main">
            <section className="world-summary" aria-label="Forever World">
              <WorldDetails snapshot={snapshot} />
              <div className="world-actions">
                <button
                  type="button" className="play"
                  onClick={() => void play()}
                ><Play fill="currentColor" /> {launchBusy ? 'Minecraft' : 'Play'}</button>
                <button
                  type="button" className="glass-button explore"
                  disabled={!visibleScene}
                  onClick={(event) => { overviewFocus.current = event.currentTarget; engine.current?.explore() }}
                ><Compass /> Explore</button>
              </div>
              {status && !staticArt && <p className="world-notice" role="status">{status}</p>}
            </section>

            <section className="media" aria-labelledby="media-title">
              <div className="media-heading">
                <h2 id="media-title">Recent Screenshots</h2>
                <button type="button" className="icon-button" aria-label="Open all screenshots" onClick={() => showGallery()}><Images /></button>
              </div>
              <div className="media-strip">
                {photos.slice(0, 3).map((item, index) => (
                  <button type="button" className="media-image" key={item.file} onClick={() => showGallery(index)} aria-label={`Open ${item.title}`}>
                    <img src={artwork(item.file)} alt={item.description} />
                  </button>
                ))}
              </div>
            </section>
          </main>
        </motion.div>

        {mode === 'explore' && (
          <div className="experience explore-ui">
            <button type="button" className="glass-button back" onClick={() => engine.current?.returnToOverview()}><ArrowLeft /> Overview</button>
            <div className="explore-tools">
              <p>Drag to orbit · Right-drag to pan · Scroll to zoom</p>
              <button type="button" className="glass-button" onClick={() => { engine.current?.resetExplore(); terrain.current?.focus() }}><RotateCcw /> Reset camera</button>
            </div>
          </div>
        )}

        {mode === 'entering' && (
          <motion.div className="experience entry-ui" initial={{ opacity: 0 }} animate={{ opacity: 1 }} transition={{ duration: 0.38 }}>
            <button ref={cancelFocus} type="button" className="glass-button back"
              disabled={launch.cancelRequested}
              onClick={() => { void invoke<LaunchStatus>('launch_cancel').then(setLaunch) }}>
              <X /> {launch.cancelRequested ? 'Cancelling…' : 'Cancel'}
            </button>
          </motion.div>
        )}
      </div>

      <Dialog view={dialog} close={() => setDialog(null)}>
        {dialog === 'gallery' && <>
          <figure className="gallery-photo">
            <img src={artwork(photo.file)} alt={photo.description} />
            <figcaption>{photo.title}</figcaption>
          </figure>
          <div className="gallery-controls">
            <button type="button" aria-label="Previous screenshot" className="icon-button" onClick={() => galleryStep(-1)}><ChevronLeft /></button>
            <span aria-live="polite">{photoIndex + 1} / {photos.length}</span>
            <button type="button" aria-label="Next screenshot" className="icon-button" onClick={() => galleryStep(1)}><ChevronRight /></button>
          </div>
        </>}
        {dialog === 'settings' && <>
          <label className="setting">
            <span><strong>Static artwork</strong><small>Use an in-game screenshot as the background.</small></span>
            <input type="checkbox" checked={staticArt} onChange={(event) => { setStaticArt(event.target.checked); writeSetting('staticArtwork', event.target.checked) }} />
          </label>
          <label className="setting">
            <span><strong>Reduce motion</strong><small>Hold the overview still and skip cinematic transitions.</small></span>
            <input type="checkbox" checked={reduced} disabled={Boolean(systemReducedMotion)} onChange={(event) => { setReduceMotion(event.target.checked); writeSetting('reduceMotion', event.target.checked) }} />
          </label>
          <label className="setting">
            <span><strong>Terrain quality</strong><small>Cinematic keeps more exact terrain in memory.</small></span>
            <select value={quality} onChange={(event) => {
              const next = event.target.value as TerrainQuality
              setQuality(next)
              try { localStorage.setItem('strata.terrainQuality', next) } catch { /* Current selection still applies. */ }
            }}>
              {Object.entries(qualities).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
            </select>
          </label>
          <label className="setting">
            <span><strong>Start at the Minecraft title screen</strong><small>Play opens Forever World directly by default.</small></span>
            <input type="checkbox" checked={mainMenu} onChange={(event) => {
              setMainMenu(event.target.checked)
              writeSetting('launchToMainMenu', event.target.checked)
            }} />
          </label>
          {!mainMenu && <label className="setting">
            <span><strong>Quick Play server</strong><small>Leave empty to enter Forever World.</small></span>
            <input className="server-address" type="text" aria-label="Quick Play server"
              autoCapitalize="none" spellCheck={false} value={server}
              onChange={(event) => setServer(event.target.value)} placeholder="Server address" />
          </label>}
          {sample && <details className="diagnostics">
            <summary>Rendering diagnostics</summary>
            <dl>
              <div><dt>Scene ready</dt><dd>{(sample.readyMs / 1000).toFixed(2)} s</dd></div>
              <div><dt>Last active frame rate</dt><dd>{sample.fps ? `${sample.fps.toFixed(1)} fps` : 'Collecting sample'}</dd></div>
              <div><dt>CPU render submission</dt><dd>{sample.submitMs ? `${sample.submitMs.toFixed(2)} ms/frame` : 'Collecting sample'}</dd></div>
              <div><dt>Last scene triangle count</dt><dd>{sample.triangles.toLocaleString()}</dd></div>
            </dl>
          </details>}
        </>}
        {dialog === 'launch' && <>
          <p className="dialog-note" role="status">{launch.message || 'Preparing Minecraft…'}</p>
          {launch.signIn && <div>
            <p className="dialog-note">Enter <strong>{launch.signIn.userCode}</strong> at {launch.signIn.verificationUri}.</p>
            <button type="button" className="glass-button" onClick={() => {
              void invoke('launch_open_sign_in').catch((error) => setStatus(String(error)))
            }}>Open Microsoft sign-in</button>
          </div>}
          {canCancel && <button type="button" className="glass-button" disabled={launch.cancelRequested} onClick={() => {
            void invoke<LaunchStatus>('launch_cancel').then(setLaunch)
          }}>{launch.cancelRequested ? 'Cancelling…' : 'Cancel launch'}</button>}
          {(launch.phase === 'failed' || launch.phase === 'world_load_failed') && launch.diagnostics && <details className="diagnostics">
            <summary>Log locations</summary>
            <p>{launch.diagnostics}</p>
            {launch.gameLog && <p>{launch.gameLog}</p>}
            {launch.crashReports && <p>{launch.crashReports}</p>}
          </details>}
        </>}
        {dialog === 'preview' && (
          <p className="dialog-note">{staticArt
            ? 'Switch off Static artwork in Settings to experience the approach through Forever World.'
            : status || 'The approach becomes available when the local terrain is ready.'}</p>
        )}
      </Dialog>
    </MotionConfig>
  )
}

createRoot(document.getElementById('root')!).render(<App />)
