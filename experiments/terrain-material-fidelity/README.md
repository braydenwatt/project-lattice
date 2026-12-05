# Terrain LOD V0.4

The default macOS launcher still uses exact tile streaming with BlueMap's distant fallback. V0.3's experimental voxel renderer is available for comparison. V0.4 adds two opt-in prototypes without changing the launcher layout, Metal composition, camera controls or atmospheric settings.

## What caused the rectangular patches

V0.3 selects one saved block column at the center of each four-by-four footprint. It preserves the sampled column's individual Y boundaries, then extrudes each material-tagged span to the whole footprint. One sample on the grass edge can therefore become a wide strip of grass or dirt. Side faces inherit the material of that extruded span even where the source slope changes composition across the face. Tall walls and a full-tile top expose the pattern most clearly.

The old shader already repeats block textures in world space, at one repeat per two blocks. That adds microtexture but cannot recover the missing per-block material distribution. The fixed representative biome tint and full saved-span skylight also make large neighboring patches appear unusually uniform. Geometry-only captures still show the large steps after the materials are removed. Material-only captures show that the discontinuities follow the four-block sampling grid.

[Geometry and material diagnostics](../../screenshots/terrain-material-fidelity/diagnostic-comparison.jpg)

## Prototypes

- **Material-aware** keeps the exact V0.3 four-by-four geometry. Its separate material field samples real block families at one-block resolution over the same horizontal extent and stores up to 16 blocks below the sampled surface. At fragment time, the shader can pick a different material on each part of a single coarse face. Upward surfaces borrow a source material only within three blocks of its height. Vertical faces look up the source layer at their actual height. If the source is missing, or the replacement would switch between solid and water, the mesh material remains in place.
- The material field restores original exported top-face biome tint where the matching family is available. The bake projected roughly **512,000** exact tint samples. Other faces use the representative family tint, and simplified geometry still uses coarse lighting. World-space textures repeat at one block in the new modes. Distant leaf cutouts use mip filtering to reduce subpixel flicker. No synthetic color noise was added.
- **Hybrid** uses two-by-two columns with one-block vertical boundaries, the same material field, and prioritized exact streaming. Near tiles retain precedence. The farther request score uses estimated projected relief in the camera direction, with a wider request ring and a small retention margin. The score uses the relief packed from the saved spans. It estimates visible relief and operates alongside frustum culling. The existing 120 MiB exact-buffer budget remains in force.
- A separate two-block vertical variant holds horizontal resolution and the surface field fixed. It is intended to expose the cost of losing thin vertical features without changing the material representation. The normal hybrid uses one-block vertical precision.

The material-aware result breaks up uniform color while the terraces remain visible. The hybrid restores a more convincing slope in the matched ridge view, especially where visible cliff and canopy tiles remain exact. It still simplifies thin vegetation and structures, and can show shoreline steps and a visible handoff as exact tiles replace spans. BlueMap's heightfield fills outside the saved-span export. No fog or grading changes were used to conceal these limits.

## Technical references

Distant Horizons keeps vertically ordered render samples, fluid attributes, and separate face texture, color and light data. Its quad builder has material/texture-aware merge inputs, treats model quads separately, and computes fluid corner drops from adjacent columns. This is a useful precedent for independent horizontal and vertical detail, for retaining side faces, and for treating water continuity as geometry. [Column data](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/main/core/src/main/java/com/seibel/distanthorizons/core/dataObjects/render/ColumnRenderSource.java) · [Quad builder](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/main/core/src/main/java/com/seibel/distanthorizons/core/dataObjects/render/bufferBuilding/LodQuadBuilder.java) · [Fluid surfaces](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/main/core/src/main/java/com/seibel/distanthorizons/core/dataObjects/render/bufferBuilding/FluidSurfaceUtil.java)

Voxy separates hierarchical world sections and asynchronous geometry requests from baked model and color data. That separation informs a future Strata implementation where the exact/LOD choice and renderable face material remain independently replaceable. Strata's current shader and exporter are original implementations. Distant Horizons Core is GPL-3.0-only. Voxy's inspected source is all rights reserved. No upstream implementation or source assets were copied. [Distant Horizons Core license](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/main/LICENSE.txt) · [Voxy model baking](https://github.com/MCRcortex/voxy/blob/dev/src/main/java/me/cortex/voxy/client/core/model/ModelFactory.java) · [Voxy async hierarchy](https://github.com/MCRcortex/voxy/blob/dev/src/main/java/me/cortex/voxy/client/core/rendering/hierachical/AsyncNodeManager.java) · [Voxy license](https://github.com/MCRcortex/voxy/blob/dev/LICENSE.md)

## Exact mesh optimization

The current exact importer already welds identical packed vertices and uses 16-bit indices per tile where possible. The [compatibility survey](exact-merge-survey.json) found 1,413,584 of 8,189,790 extended-exact triangles (17.3%) met the initial axis alignment, unit extents, per-face color/AO/light, and opaque material checks. This is an upper bound before face pairing, adjacency, UV and orientation checks. Exact merging remains at the survey stage. A repeat-aware compatible-quad path would need to preserve texture orientation and lighting discontinuities before taking credit for any savings.

## Matched evidence

- [Panorama](../../screenshots/terrain-material-fidelity/panorama-comparison.jpg) · [Mountain crops](../../screenshots/terrain-material-fidelity/mountain-crops.jpg)
- [Vertical precision](../../screenshots/terrain-material-fidelity/vertical-comparison.jpg) · [Hybrid in the signed desktop app](../../screenshots/terrain-material-fidelity/desktop-hybrid.png)
- [Exact motion](../../screenshots/terrain-material-fidelity/exact-motion.mp4) · [V0.3 voxel motion](../../screenshots/terrain-material-fidelity/voxel-motion.mp4) · [Material-aware motion](../../screenshots/terrain-material-fidelity/material-motion.mp4) · [Hybrid motion](../../screenshots/terrain-material-fidelity/hybrid-motion.mp4)

Stills use the same 1240 × 710 resolution, camera, texture phase, Amber lighting and 4× MSAA. V0.3 and material-aware start with identical exact coverage and span geometry. Hybrid stills allow the streamer to settle at the same pose. Motion clips use the same native-window camera route. They are screen recordings and can include missed display frames or window capture artifacts.

At the same mountain pose with exact streaming disabled, quantizing only the span height to two-block steps reduced LOD buffers and texture memory from 96.1 to 77.0 MiB and submitted triangles from 1.49M to 1.20M. It widened the stair steps and removed some of the thin bright ridge and shoreline bands. The hybrid keeps one-block vertical precision.

## Performance

Apple M5 and Metal. Each mode ran the same 90-frame camera tour twice at 1240 × 710, 30 Hz, Amber lighting, frozen texture phase and 4× MSAA. The second pass reversed the order. The first three modes hold their exact tile sets fixed. Hybrid requests and evicts exact tiles while moving. GPU time is measured by timestamps. CPU is renderer process usage as a percentage of one core. The table shows ranges across two runs. Submitted triangles are from the final measured frame.

| Mode | GPU p50 | GPU p95 | CPU | Steady footprint | After GPU release | Submitted triangles |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Extended exact | 7.6–10.9 ms | 16.0–16.6 ms | 3.0–5.1% | 1,116–1,119 MiB | 472–475 MiB | 3.07M |
| V0.3 voxel | 5.0–5.4 ms | 9.8–11.4 ms | 2.3–2.5% | 391–579 MiB | 115–199 MiB | 1.19M |
| Material-aware | 4.7–6.8 ms | 8.5–13.7 ms | 1.8–2.6% | 395–406 MiB | 106–117 MiB | 1.19M |
| Hybrid | 7.5–9.6 ms | 20.1–22.7 ms | 14.2–18.3% | 549–550 MiB | 168–169 MiB | 3.18M |

Hybrid issued 96 uploads and 62 evictions per run. Exact GPU buffers peaked just below 120 MiB versus 477 MiB for extended exact. Hybrid's simplified geometry and surface field add 96.1 MiB. The worst queued request took 275–276 ms to appear on the GPU. Hybrid's median frame interval held at 33.3 ms, with the first run reaching 37.1 ms at p95. In the motion recordings, water and silhouettes near the coverage boundary still visibly change at handoff. Improve exact tile upload pacing and keep water coverage stable between representations before reconsidering defaults.

[Extended exact raw runs](exact-1.json) · [Second run](exact-2.json) · [V0.3](voxel-1.json) · [Second run](voxel-2.json) · [Material-aware](material-1.json) · [Second run](material-2.json) · [Hybrid](hybrid-1.json) · [Second run](hybrid-2.json)

## Reproduce

From the Strata root:

```sh
STRATA_LOD=surface ./experiments/native-renderer/run-native.sh --grade amber --camera mountains
STRATA_LOD=hybrid STRATA_STREAM=on ./experiments/native-renderer/run-native.sh --grade amber --tour
STRATA_LOD=hybrid STRATA_LOD_VERTICAL=2 ./experiments/native-renderer/run-native.sh --grade amber --camera mountains
open -na "$PWD/src-tauri/target/release/bundle/macos/Strata.app" --env STRATA_LOD=hybrid
```

`export_surfaces.py` reads copied Anvil regions and the local BlueMap export. It requires nbtlib and NumPy. The packaged data is derived from this world and is intended for the local launcher.
