# Cinematic Renderer V0.3

The macOS Tauri launcher still runs the Rust/wgpu renderer behind the React interface. The release enables bounded exact-tile streaming when its material catalog is available. The saved-span renderer and neutral daylight are evaluation modes. Golden-hour presentation, launcher UI and camera transitions remain in place.

## Neutral daylight

The neutral diagnostic uses the existing Minecraft texture array, exported per-vertex biome color, baked AO and saved light values. It uses face-dependent block shading, a simple daytime sky and a distant fade. It omits the cinematic sunlight, clouds, grading and water reflection. The neutral shot looks flatter and greener in some terrain, helping isolate the differences from the cinematic key light and exposure. The saved-span layer uses representative tints for its coarse materials, so it does not reproduce per-block biome variation at range.

The supplied in-game screenshots are useful visual references and differ in pose, lighting and rendering configuration. No same-position, same-FOV vanilla client capture was available. The neutral grade is an approximation and the comparisons cannot establish vanilla color equivalence. No Minecraft instance was launched or original files changed.

## Sampling and captures

The default mip bias is −0.25. Level-zero magnification remains nearest. At oblique minification, the shader uses a separate 4× anisotropic sampler when the adapter reports support. Cutouts keep their existing nearest-only path. The close-up at bias 0 retains the roof shape with softer color patterns. Bias −0.55 retains the most fine detail and shows more fine-grained patterning on shingles and vegetation. The middle setting retains masonry detail without emphasizing as much of that pattern. The captures use the same linear-light, alpha-weighted mip generation. Compare apparent stability on the recorded tour, which uses a fixed route and a frozen animation phase. Video compression and capture cadence limit how finely the clips can expose shimmer.

- [Roof and material bias crops](../../screenshots/native-terrain-engine/sampling-crops.jpg)
- [Settlement](../../screenshots/native-terrain-engine/overview-comparison.jpg) · [Waterfront](../../screenshots/native-terrain-engine/waterfront-comparison.jpg) · [Mountains](../../screenshots/native-terrain-engine/mountains-comparison.jpg)
- [Bias 0 tour](../../screenshots/native-terrain-engine/bias-0.mp4) · [Bias −0.25 tour](../../screenshots/native-terrain-engine/bias-025.mp4) · [Bias −0.55 tour](../../screenshots/native-terrain-engine/bias-055.mp4) · [Streaming and LOD tour](../../screenshots/native-terrain-engine/streaming.mp4)

The panoramic and waterfront V0.2 columns use the preserved prior binary. The mountain view uses the V0.2 bias and disables anisotropy in the new binary because the archived binary has no mountain camera. The neutral column changes lighting intentionally. All other columns in each still use the same pose, 1240 × 710 render pixels and cinematic Amber parameters. Comparison screenshots with streaming enabled show the initial exact-tile set plus saved-span coverage.

The launcher retains a 1.5× Retina terrain cap. The matched scale test uses 1438 × 824, 1860 × 1065 and 2480 × 1420 render pixels for a 1240 × 710 logical window. The tradeoff is fill cost under 4× MSAA. The interface stays at the display scale.

## Residency

- BlueMap PRBM remains the exact mesh format. The export catalog maps the 459 referenced material IDs to stable texture-array layers.
- One background worker reads, decompresses and packs requested meshes. Candidate ordering favors tiles near the camera target and ahead of the view. The request queue, decoded queue and number of uploads per frame are bounded.
- Each exact tile owns its GPU buffers. The exact arena has a 120 MiB budget with a wider retention ring than its request ring. Frustum culling applies to resident tiles before rendering. Stale results outside the requested area are discarded.
- Coverage updates after upload commands are queued on the same wgpu queue. The old heightfield or saved-span layer fills nonresident tiles and becomes visible again on eviction. The handoff can still show a geometric pop. It does not blend geometry across LOD boundaries.
- Frame requests continue while tiles are pending, including after the camera stops. The existing inactive-window policy still pauses frame delivery. The fixed settlement shadow cache currently continues using its initial exact coverage during streaming.
- The 120 MiB limit covers exact GPU vertex and index buffers. The texture atlas, shadow/raster targets, CPU decode queues and optional saved-span mesh are separate. Initial asset preparation can still delay first frame.

## Saved-block LOD

The prototype reads the workspace's copied Anvil regions and selects actual block columns every four horizontal blocks. It stores merged material-tagged vertical runs within 34 blocks of the top sampled surface. It preserves horizontal tops, vertical sides, water and a subset of trunk and leaf silhouettes. The compact export contains 33,790 columns. Rust builds exposed axis-aligned faces and samples repeating material textures. Coverage masking lets exact tiles replace the saved spans. Beyond the covered area the BlueMap heightfield remains the fallback.

Coarse materials group block states into families. Small structures, local biome borders, canopy shape and overhangs can be lost. The coarse mesh is currently one resident buffer pair. It needs partitioning and culling, a coverage-aware downsample, and transitions that align water and adjacent terrain. The prototype remains opt-in pending those improvements.

Distant Horizons informed the use of multiple vertically ordered material samples and neighbor-aware side faces. Voxy informed the distinction between hierarchical data, asynchronous requests and resident geometry. Their respective source licenses govern their code. This implementation uses independent Rust, WGSL and Python. [Distant Horizons column source](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/main/core/src/main/java/com/seibel/distanthorizons/core/dataObjects/render/ColumnRenderSource.java) · [Distant Horizons Core license](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/main/LICENSE.txt) · [Voxy async node manager](https://github.com/MCRcortex/voxy/blob/dev/src/main/java/me/cortex/voxy/client/core/rendering/hierachical/AsyncNodeManager.java) · [Voxy license](https://github.com/MCRcortex/voxy/blob/dev/LICENSE.md)

## Reproduce

Run from the Strata root. The bundled local terrain assets can be regenerated using `catalog.py` and `export_spans.py` in this directory. The latter reads only a **copied** region directory and uses nbtlib and NumPy.

```sh
STRATA_STREAM=on STRATA_LOD=voxel ./experiments/native-renderer/run-native.sh --grade neutral
STRATA_MIP_BIAS=-0.55 STRATA_ANISO=off ./experiments/native-renderer/run-native.sh --grade amber
STRATA_STREAM=on STRATA_LOD=voxel ./experiments/native-renderer/run-native.sh --grade amber --tour --benchmark --frames 90 --hz 30
open -na "$PWD/src-tauri/target/release/bundle/macos/Strata.app" --env STRATA_LOD=voxel
```


## Measurements

Two 90-frame runs per variant on Apple M5 Metal, scheduled at 30 Hz with 4× MSAA and texture animation frozen. The second run reverses the order. The GPU values are world-pass timestamps. The moving rows use the same out-and-back path at 1240 × 710. Bias rows keep static tile residency while the camera moves, isolating sampling. The three scale rows use the same fixed camera. V0.2's archived binary lacks the tour mode, so its row is a fixed reference. None of the GPU timings include Tauri composition or display presentation.

| Variant | GPU p50 / p95 (ms) | CPU share of one core | Physical footprint steady → after device drop (MiB) |
| --- | ---: | ---: | ---: |
| V0.2 fixed overview | 5.31 / 8.99 | 2.2% | 654 → 412 |
| Bias 0, moving | 3.35 / 7.86 | 2.8% | 576 → 328 |
| Bias −0.25, moving | 3.29 / 7.57 | 2.6% | 577 → 329 |
| Bias −0.55, moving | 3.48 / 6.82 | 3.1% | 580 → 333 |
| 1.16×, fixed | 7.27 / 11.24 | 3.4% | 589 → 333 |
| 1.5×, fixed | 8.94 / 15.18 | 3.1% | 617 → 334 |
| 2× Retina, fixed | 10.93 / 18.05 | 2.8% | 677 → 346 |
| Extended exact, moving | 8.04 / 19.66 | 3.6% | 1678 → 1033 |
| Streaming, moving | 5.73 / 11.79 | 21.2% | 602 → 340 |
| Streaming + spans, moving | 6.67 / 15.97 | 17.4% | 656 → 367 |

Streaming with spans uploaded 96–96 tiles and peaked at **105.4 MiB** for exact buffers. The span buffer pair adds **25.9 MiB**. The longest requests took **272–273 ms** from queue insertion to upload, including the one-upload-per-frame wait. Callback interval p95 was **36.43 ms** in these paced offscreen runs. That interval reflects the benchmark scheduler, and cannot establish desktop presentation pacing. Process footprint varies with allocator and driver behavior, even after scene/device release. Per-run JSON includes geometry descriptors, CPU utilization, residency counters and frame intervals.

[Desktop reference](../../screenshots/native-terrain-engine/desktop-reference.png) · [Desktop with streaming and spans](../../screenshots/native-terrain-engine/desktop-voxel.png)
