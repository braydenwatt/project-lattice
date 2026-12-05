# Matched desktop benchmark

Apple M5, macOS, release build, 1,240 × 710 render pixels, 4× MSAA, fixed overview and waterfront cameras. Both engines used the same Forever World export, the same 121 detailed tiles and the first nine coarse height/color tiles. Both held the texture animations at the first frame and used the same camera FOV, clipping interval, tint, directional light and distance haze. The comparison omits dashboard overlays. [Side-by-side captures](evidence/comparison.png) · [Native window capture](evidence/native-window.png) · [Recorded data](evidence/benchmarks.json)

## Timed runs

Medians of three 150-frame runs per camera, scheduled one frame every 33.3 ms. Startup ends at the first finished frame. The native test measured local files and an offscreen target; the WebKit test measured a loopback server and a windowed WKWebView hosting the unchanged LivingRenderer. The startup numbers describe these paths, with warm OS file caches. They are not app-window startup or cold-install measurements.

| 30 Hz metric | Native overview | WebKit overview | Native waterfront | WebKit waterfront |
| --- | ---: | ---: | ---: | ---: |
| Start to first rendered frame | 209 ms | 1,433 ms | 178 ms | 1,418 ms |
| CPU use, as % of one core | 1.5% | 40.4% | 1.7% | 40.3% |
| CPU-side submission interval, median | 0.25 ms | 5.0 ms | 0.29 ms | 5.0 ms |
| Process physical footprint, approximate | 622 MiB | 859 MiB | 623 MiB | 824 MiB |
| Draw calls per frame | 129 | 1,935 | 113 | 1,848 |
| Triangles submitted | 786,629 | 823,988 | 848,221 | 838,748 |
| Native GPU pass median / p95 | 5.64 / 9.15 ms | — | 4.76 / 7.70 ms | — |

Process CPU comes from Mach cumulative user plus system times divided by wall time. The WebKit total includes the benchmark host and its newly created WebKit helpers. The memory column uses physical-footprint accounting, which can include graphics allocations or memory charged by the OS. Submission measures host-side command work and has different IPC and presentation costs. The transparent pass and coarse layer cull differently, so the submitted-triangle counts can differ even when the underlying exported terrain and camera are identical.

### GPU timing at a one-frame-per-second cadence

WebKit exposes no `EXT_disjoint_timer_query_webgl2` on this Mac. A targeted Xcode Metal System Trace captured the WebKit GPU helper instead. At the measured trace cadence of about one frame per second, the terrain is the first large render command buffer in each burst. The measurement spans its first active GPU interval to its last active fragment interval, excluding the following presentation buffers. Native used pass timestamp queries at the same cadence. The scopes are close enough for an exploratory comparison, with GPU idle-clock behavior and command-buffer boundaries still affecting the values.

| Camera | Native timestamp median, 10 frames | WebKit traced median |
| --- | ---: | ---: |
| Overview | 6.80 ms | 12.76 ms over 6 complete buffers |
| Waterfront | 6.32 ms | 11.91 ms over 7 complete buffers |

The trace does not establish WebKit’s sustained 30 Hz GPU frame time. The diagnostic WebGL fence includes IPC, scheduling and polling and is not a GPU-timestamp proxy.

## Resource release

The native overview’s physical footprint fell from about **622 MiB to 393 MiB** after render targets, buffers and textures were released and the queue drained, a drop of about **230 MiB**. Dropping the Metal device and instance left the measured footprint at about 393 MiB after another 1.5 s. This demonstrates scene release without a guarantee that in-process allocator and graphics-driver memory returns to the launch footprint. Allocation lifetime and reusable scene memory deserve separate profiling before embedding this in the launcher.

The equivalent WebKit overview went from about **859 MiB to 805 MiB** after `LivingRenderer.dispose()`, then to about **467 MiB** after explicit WebGL context loss. The standalone harness released its view and exited. Its process group was gone at the final sample. Waterfront teardown varied by run, and one run sampled view closure without requesting context loss. In a long-lived app, preloaded launcher state and app-wide WebKit allocations remain distinct from world-owned scene buffers.

## Geometry and visual parity

- The detailed window contained 4,546,110 exported source vertices and 1,515,370 source triangles. Welding identical indexed vertices produced 2,931,401 vertices, a 35.5% reduction, with all source triangles retained. The combined GPU vertex and index arenas total **87.9 MiB**, versus **125.7 MiB** for the original decoded per-vertex attributes, a reduction of about **30%**. 117 of the 121 detailed tiles used 16-bit indices.
- The mesh references 377 of the export’s 2,148 block textures. The GPU block array holds about 7.9 MiB including mips. The single coarse texture array holds about 17.2 MiB. These sizes are resource descriptions and exclude upload staging, MSAA/depth targets and native driver bookkeeping.
- Disabling overview frustum tests increased draw calls from 129 to 227 and total submitted triangles from 786,629 to 1,560,371. The separate unculled run measured 5.99 ms median native GPU time, so frustum culling clearly reduced workload while this single test showed a smaller GPU-time difference.
- The conservative geometry survey found 225,781 triangles, about 14.9%, on flat, integer-aligned, unit-square extents with uniform per-triangle tint, AO, and lighting. They still need to pair into quads and find compatible neighboring faces before a merge. The proof intentionally keeps the original topology.
- Mean absolute per-channel RGB difference was **1.22/255** in the overview and **1.71/255** at the waterfront. The near shoreline, blocks, facades and relief line up closely. Texture mip generation, transparency ordering, coarse grid sampling and linear versus logarithmic depth can differ at individual edges. The prototype holds animation at frame zero and renders a fixed detail window. Animated water, dynamic tile streaming, occlusion culling and UI compositing were outside the matched run.
