# Cinematic Renderer V0.2

The macOS launcher now uses corrected block mipmaps and a 1.5× maximum terrain raster scale on high-DPI displays, up from 1.16×. The previous 1.16× scale remains in desktop review mode for matched comparisons. Extended exact-detail terrain is an experimental launch option.

## Texture audit

- The previous renderer and Cinematic V0.1 both use nearest magnification, nearest sampling within each mip, linear interpolation between mips, 4× MSAA and a 1.16× desktop raster scale cap. V0.1 did not introduce bilinear magnification or a post-processing blur. The same-pose captures reproduce the perceived regression with those settings held fixed. V0.1's lighting changes reduce contrast on some surfaces, including the shaded shingles, and make pre-existing texture losses more apparent.
- Opaque blocks and animated frames were expanded to the texture array's shared square dimension with nearest filtering. That preserves each source texel at base level. The old chain applies a triangle filter repeatedly across encoded RGBA byte values. It diffuses high-frequency texture detail and blends RGB from transparent pixels into the next mip.
- V0.2 builds linear-light, alpha-weighted 2×2 mip levels and applies a modest −0.55 mip bias for ordinary block textures. The cutoff materials keep their existing nearest-only behavior. Animated frames use the same pipeline and their exported frame order. There is no sharpening pass. The revised crops retain finer marks in the roof, tower stone and grass with the same geometry, lighting, framebuffer and antialiasing. The sharper mip selection may expose shimmer on very fine distant surfaces and needs a motion study.
- A 1240 × 710 logical Retina window previously scaled roughly 1438 × 824 terrain pixels into 2480 × 1420 physical pixels. The new cap yields 1860 × 1065 terrain pixels, while 1× displays keep native size. The UI still composites at its normal device scale. The terrain cap balances additional detail against the fill cost of 4× MSAA.

## Matched visual evidence

Each panel uses the same camera, render resolution and animation phase within its row. The previous-native column uses the legacy Amber lighting for historical comparison. The other four use identical cinematic lighting. The previous-native and V0.1 columns use V0.1 sampling. The extended column changes territory only. Combined changes both geometry and sampling. The desktop shots use the same React darkness mask. Texture crops are enlarged by nearest neighbor.

- [Panoramic terrain](../../screenshots/texture-terrain-fidelity/overview-comparison.jpg) · [Panoramic desktop](../../screenshots/texture-terrain-fidelity/desktop-overview-comparison.jpg)
- [Waterfront terrain](../../screenshots/texture-terrain-fidelity/waterfront-comparison.jpg) · [Waterfront desktop](../../screenshots/texture-terrain-fidelity/desktop-waterfront-comparison.jpg)
- [Roof, stone and grass close-ups](../../screenshots/texture-terrain-fidelity/texture-crops.png)
- [Extended exact blocks with the heightfield disabled](../../screenshots/texture-terrain-fidelity/exact-only.png)

## Terrain and streaming

The legacy distant layer reads BlueMap's packed color and height textures. For each 500-block tile it draws a 50 × 50 triangulated grid. A vertex samples elevation about every ten blocks and the triangle interpolates across the resulting surface. The fragment shader samples color at a finer frequency than the geometry supports. This produces sloped triangles with stretched color and cannot reproduce overhangs, trees, cliff faces, or vertical block steps. A tile occupancy mask hides that layer where exact PRBM meshes are present.

The extended option uses the existing export and expands the exact detail radius from 176 to 352 blocks. The referenced scene includes 529 tiles with actual Minecraft terrain, material UVs and block model geometry. It required no new export and changes no save data. The exact-only capture disables the heightfield so the open boundaries are visible. The default keeps the smaller resident detail set because the extended set raises GPU work and process memory substantially. There is no increased fog.

Distant Horizons stores multiple vertical slices per column, supports material and fluid attributes, and builds faces using adjacent column sets. Voxy uses hierarchical world sections and queues geometry builds asynchronously when geometry is missing. Distant Horizons Core is GPL-3.0-only and Voxy's visible repository is all rights reserved. No code or assets were imported. [Distant Horizons column source](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/main/core/src/main/java/com/seibel/distanthorizons/core/dataObjects/render/ColumnRenderSource.java) · [Distant Horizons Core license](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/main/LICENSE.txt) · [Voxy asynchronous node management](https://github.com/MCRcortex/voxy/blob/dev/src/main/java/me/cortex/voxy/client/core/rendering/hierachical/AsyncNodeManager.java) · [Voxy license](https://github.com/MCRcortex/voxy/blob/dev/LICENSE.md)

For Strata, generate an intermediate representation from the saved block layers. Start with 2×2 horizontal cells containing material-tagged vertical spans and explicit water. Emit axis-aligned top and exposed side faces, and merge coplanar faces with compatible material, light and coverage. Keep exact PRBM meshes for structures, foliage and near silhouettes. Use projected error and hysteresis to select levels, and keep adjacent coverage in place until a replacement mesh is resident. The BlueMap height PNG alone cannot reconstruct buried or overhanging spans. Actual voxel-preserving LOD meshes remain future work.

The camera-driven prefetch probe uses the production PRBM reader. It selects tiles around each sampled camera center, validates decompressed packets in parallel batches, and enforces a 64 MiB resident packet-cache budget. The probe exercises CPU staging. The launcher still uses a static GPU arena. A live streamer needs cancellable background prioritization, a stable material atlas and bounded per-frame uploads. Publish the occupancy mask after an upload finishes to prevent visible holes or cross-LOD overlap. [Prefetch trace](prefetch.json)

## Benchmark

Apple M5 Metal, release, one 90-frame run per row paced at 30 Hz. Overview camera and 4× MSAA are fixed. The first five rows hold framebuffer size fixed. The last two isolate the raster scale change. Animation is frozen for repeatability. Geometry and texture bytes are buffer and texture descriptors and exclude render targets, shadow maps, and driver overhead. Footprint is whole-process physical memory. GPU timings are native pass timestamps.

| Variant | Pixels | Resident detail tiles | Triangles submitted | Geometry and texture MiB | Process MiB | GPU p50 / p95 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Previous native | 1240 × 710 | 121 | 786,629 | 113 | 334 | 6.08 / 9.57 |
| Cinematic V0.1 | 1240 × 710 | 121 | 786,629 | 113 | 359 | 5.15 / 9.23 |
| Corrected sampling | 1240 × 710 | 121 | 786,629 | 113 | 335 | 4.82 / 9.07 |
| Extended exact detail | 1240 × 710 | 529 | 3,066,459 | 503 | 1858 | 8.77 / 21.56 |
| Combined | 1240 × 710 | 529 | 3,066,459 | 503 | 1051 | 8.01 / 15.68 |
| Corrected at 1.16× | 1438 × 824 | 121 | 786,629 | 113 | 341 | 7.55 / 16.26 |
| Corrected at 1.5× | 1860 × 1065 | 121 | 786,629 | 113 | 397 | 12.40 / 17.35 |

Prefetch decoded 49 tiles in 22.73 ms on the initial window. One-tile moves reused up to 49 of 49 tiles. Move steps took 0.16–2.74 ms, including lookup, decompression and validation for misses. The cache caps resident packet bytes, while workers temporarily hold up to one decode batch. This is not a GPU upload or frame-pacing result.

The extended terrain's visual improvement confirms the need for staged residency and a voxel LOD rather than simply keeping the entire scene in the arena. Benchmark JSON files are beside this report.

## Reproduce

From the Strata root:

```sh
STRATA_TERRAIN=extended STRATA_ANIMATION=off ./experiments/native-renderer/run-native.sh --grade amber --camera overview
STRATA_TERRAIN=extended STRATA_HEIGHTFIELD=off ./experiments/native-renderer/run-native.sh --grade amber
./experiments/native-renderer/run-native.sh --prefetch-probe
open -na "$PWD/src-tauri/target/release/bundle/macos/Strata.app" --env STRATA_TERRAIN=extended
```

For the historical sampling use `STRATA_TEXTURES=v01`. To reproduce the previous-native lighting too, use `STRATA_LIGHTING=legacy`. For a fixed desktop review use `--args --cinematic-review=amber,amber` after all environment switches. Set `STRATA_CAPTURE_POSE=waterfront` for the second camera.
