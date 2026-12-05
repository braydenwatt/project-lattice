# Strata native Slint lab

**Recommendation: keep Tauri with the native wgpu terrain renderer as the launcher architecture for now.** Slint proved single-window GPU interoperability on macOS. The tested FemtoVG prototype used substantially more CPU during continuous rendering, and the 60 Hz tail missed the intended cadence. The current Tauri app already renders terrain through native Metal, so the earlier Three.js-to-wgpu gain is available without changing interface frameworks.

## Run locally

From the Strata root. Use the workspace Rust toolchain if Cargo is installed under `.toolchain`.

```sh
export RUSTUP_HOME="$PWD/.toolchain/rustup" CARGO_HOME="$PWD/.toolchain/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
cargo build --locked --release --manifest-path experiments/slint-hero/Cargo.toml
./experiments/slint-hero/target/release/strata-slint-lab
./experiments/slint-hero/target/release/stress
```

The binaries read `public/world/forever` and `public/art` in this checkout. The original Minecraft installation, save, Java BlueMap processor and Tauri application are outside the experiment. Supplied gallery files have JPEG signatures despite their extensions, so the lab decodes them by content.

## What the lab proved

Slint 1.12.1 and wgpu 24.0.5 share one wgpu instance, adapter, device and queue. A rendering notifier resolves the original 4× MSAA world pass to an RGBA8 texture. Slint imports that texture as an image and samples it directly. There is no CPU terrain pixel transfer. Benchmark mode reads back only timestamp values. The scene, texture array, tile mask, terrain shader and native culling come from the existing renderer crate. A resize replaces the render targets while keeping the scene. BlueMap remains responsible for creating the source geometry and texture data.

The supplied brief included no separate screenshot file. I captured the current Tauri build as the visual comparison. [Tauri reference](evidence/tauri-reference.png) · [Slint overview](evidence/overview.png) · [Explore](evidence/explore.png) · [Entry](evidence/entry.png) · [Arrival](evidence/arrival.png) · [Recorded callback walkthrough](evidence/demo.mp4)

The prototype uses a native title bar, side and bottom dark fades with a radial layer, solid-white Play, and screenshot artwork fallback. The recorded walkthrough uses the same callbacks as the controls. The saved-player lookup uses the export’s clearance data and finds an outdoor approach next to the covered saved position. The path uses a uniform spline with clearance checks. The production build’s camera controller and exact typography, masks, icons and focus behavior still differ. Texture animation and camera-driven tile streaming remain absent from both current native implementations. Settings are per session in the lab. Reduced-motion, pan, zoom, gallery and modal focus need separate acceptance testing.

## Framework stress test

The separate binary opens 800 synthetic entries in a virtualized list with live search, reverse sorting, a retained multi-selection set and an inspector. Other tabs contain selectable paths for a small dependency graph and branching history, pan/zoom, a selection animation and gallery loading. The list and gallery use built-in widgets. This prototype still needs a real multicolumn grid, richer context menus and tooltip tests, keyboard graph traversal, and a screen-reader audit. The screenshot verifies the running list view. [Stress window](evidence/stress.png)

## Performance

Apple M5, release builds, same export, fixed overview, Amber, 1240 × 710 scene pixels, 4× MSAA. One 180-frame run per cell. Slint owns a visible macOS window and draws the interface. The standalone probe is offscreen. GPU numbers cover the world pass only. CPU process readings are approximate and include UI work in Slint. Frame pacing is the render callback interval, which excludes display compositor timing.

| Measurement | Standalone 30 Hz | Slint 30 Hz | Standalone 60 Hz | Slint 60 Hz |
| --- | ---: | ---: | ---: | ---: |
| World GPU p50 | 6.37 ms | 6.65 ms | 5.74 ms | 6.28 ms |
| World GPU p95 | 9.28 ms | 10.59 ms | 9.26 ms | 11.13 ms |
| Slint callback spacing p50 / p95 | — | 33.36 / 34.77 ms | — | 17.25 / 27.90 ms |
| Process CPU, one core = 100% | 2.0% | 69.2% | 4.5% | 94.8% |
| Process physical footprint | 622 MiB | 957 MiB | 633 MiB | 920 MiB |
| First world frame / first world submit | 211 ms | 1,195 ms | 268 ms | 412 ms |
| Window show call returned | offscreen | 829 ms | offscreen | 224 ms |

A separate foreground stack sample reached FemtoVG item traversal and font layout during redraw. This supports investigating cached or independently scheduled UI rendering, while leaving the exact cost of GPU compositing unresolved. The startup readings varied with launch conditions. A completed GPU frame, first submitted world frame, and a window show call describe distinct events. The table does not establish end-to-end presentation latency, camera-motion frame pacing or separately timed Slint compositing. The two world-pass paths use the same material arrays and submit 786,629 triangles at the fixed overview. GPU buffers report approximately 88 MiB for packed geometry and 25 MiB for the material and LOD textures, excluding render targets and driver overhead.

The Tauri reference uses the same renderer and a WKWebView UI above Metal. The live Tauri sample is host-process accounting, so it excludes WKWebView helpers and WindowServer and has a different viewport and camera. The Tauri release has no matched 60 Hz overview mode or world pass timestamp stream. The archived Three.js benchmark is useful historical evidence for the move to native terrain and is a different baseline from today’s Tauri application. [Historical rendering comparison](../native-renderer/BENCHMARKS.md) · [Current native grade benchmark](../cinematic-fidelity/README.md#native-rendering-performance)

### Live, inactive and minimized

Two-second process samples, one run per state. Tauri numbers cover its host process only. Process footprint includes renderer and UI allocations charged to each sampled process.

| App and state | CPU as share of one core | Physical footprint |
| --- | ---: | ---: |
| Tauri foreground | 4.0% | 650 MiB |
| Tauri minimized | 0.4% | 579 MiB |
| Slint foreground | 65.6% | 943 MiB |
| Slint inactive | 0.4% | 844 MiB |
| Slint minimized | 0.3% | 844 MiB |

The first Slint build continued drawing while inactive or minimized. The final build gates overview and flight redraws on native focus and minimized state. A periodic timer still polls window state, and the world remains resident for quick return. The 30/60 Hz benchmark mode intentionally bypasses that gate. This comparison leaves total Tauri app-group memory, end-to-end compositing time and per-frame camera-motion pacing unresolved.

### The remaining 393 MiB

I sampled the standalone process with `vmmap -summary` after its scene and device teardown. The repeat measured **394.2 MiB** physical footprint. About **320.7 MiB** was resident in empty MALLOC_LARGE and MALLOC_SMALL regions. Resident IOAccelerator and IOSurface mappings were about **3 MiB** in that snapshot. This strongly attributes the residual to allocator-retained dirty pages on that run. It does not identify every original allocation or prove the long-lived process is leak-free. The lab retains the scene when showing its gallery or static art, and releases it at rendering teardown. [VM map](evidence/teardown-vmmap.txt) · [Teardown probe](evidence/teardown.json)

### Reproduce timing

```sh
STRATA_BENCH_HZ=30 ./experiments/slint-hero/target/release/strata-slint-lab
STRATA_BENCH_HZ=60 ./experiments/slint-hero/target/release/strata-slint-lab
./experiments/native-renderer/run-native.sh --camera overview --grade amber --benchmark --frames 180 --hz 30
./experiments/native-renderer/run-native.sh --camera overview --grade amber --benchmark --frames 180 --hz 60
```

## Platform and licensing assessment

The Metal path and AppKit decorations ran locally. Slint and wgpu are pinned because changing the wgpu major version breaks native texture type sharing. Built-in accessibility support was enabled. VoiceOver, Windows screen readers, mixed-DPI monitors, DX12/Vulkan texture import, GPU selection on mixed-vendor adapters, and installer/signing workflows remain unverified. No Windows environment was available. The pinned Slint package offers GPL-3.0-only, Slint Royalty-free 2.0 and Slint Software 3.0 license alternatives. Check the actual product and distribution terms before choosing one. Keep the existing [BlueMap and renderer notices](../native-renderer/licenses/) with any distribution, and keep the local world export and captures private.

Qt/QML can host native graphics through its render-thread integration. It would introduce a separate cross-language and graphics interoperability exercise. Keeping Tauri with the native renderer already gives the project the working camera and visual reference. Slint remains useful as a prototype, with migration reconsidered after an optimized UI path can demonstrate acceptable CPU use and comparable pacing on both target platforms.

[Slint wgpu import example pinned to 1.12.1](https://github.com/slint-ui/slint/tree/v1.12.1/examples/wgpu_texture) · [Pinned Slint source licenses](https://github.com/slint-ui/slint/tree/v1.12.1/LICENSES) · [Qt Quick scene graph](https://doc.qt.io/qt-6/qtquick-visualcanvas-scenegraph.html)
