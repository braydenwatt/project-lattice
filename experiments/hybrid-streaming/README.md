# Hybrid terrain streaming

This pass keeps the native wgpu renderer and V0.4's saved terrain, surface field, and 120 MiB exact-tile budget. Strata's renderer and visual comparison tool share the changes. The old V0.3 voxel mode is still opt-in.

## What changed

- **Draw less terrain.** Hybrid span indices are grouped by the same 32-block footprint as the exact renderer. The render pass skips batches covered by an installed exact tile and batches outside the camera frustum. Adjacent visible ranges use one draw where possible. Span geometry, block textures, saved biome tint, lighting and fog remain as in V0.4.
- **Keep imminent work at the front.** Two exact requests can be in flight. The ranking gives preference to near tiles, visible relief, and mixed land/water tiles. A capped lead extrapolates the camera target's recent movement to prioritize candidate requests. It does not influence which resident tiles get evicted. A tile has to improve priority by a margin before replacement. The scheduler reserves room for the whole incoming tile before making any eviction.
- **Pace uploads.** The loader prepares compact indices away from the render thread and releases the 32-bit copy when possible. A frame can install two small tiles within 960 KiB, or one larger tile. The measurements separate request-to-worker completion, worker completion-to-install, and overall latency. Installation is CPU submission to wgpu and does not measure when a frame reaches the display.
- **Soften changes in canopy and along the shore.** New exact tiles replace the spans over 160 ms. Both representations use complementary ordered coverage, including transparent water. Exact remains preferred in visible mixed shoreline tiles. Existing blocks, canopy placement and water textures supply the color. Differences in shoreline shape and sparse foliage can still change during the transition, especially when an exact tile is evicted. Keeping recently visible shoreline tiles around costs exact-buffer space.

An intermediate attempt at retaining 24 MiB of decoded CPU meshes recorded zero hits on the measured out-and-back path. It was removed. GPU submissions fell after span culling, while request queue shortening removed most of the previous delay. The GPU can still be busy on frames that introduce exact roofs, canopies and water.

## Evaluation

The benchmark uses an Apple M5 and Metal, 1240 × 710, 4× MSAA, fixed Amber lighting and texture phase. It follows the same 90-frame camera route at 30 Hz in both directions of test ordering. Before and after use the same assets. The comparison includes extended exact with its exact tile set already resident. The motion clips use the live native window on the 12-second version of the route. The stills are matched at the mountain camera after settling.

| Mode | GPU p50 / p95 | CPU, one core | Physical footprint | After GPU release | Final triangles | Worst tile install |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| V0.4 hybrid | 7.5–9.3 / 18.5–18.7 ms | 20.7–24.0% | 553–921 MiB | 141–172 MiB | 3.18M | 271–272 ms |
| Paced hybrid | 7.0–7.7 / 14.6–16.8 ms | 23.0% | 761–763 MiB | 380–382 MiB | 2.03M | 72 ms |
| Extended exact | 7.4–11.3 / 19.5–21.3 ms | 4.4% | 1,651–1,656 MiB | 1,007–1,012 MiB | 3.07M | All exact tiles resident |

The paced hybrid submitted 36% fewer triangles in the final frame and reduced worst observed request-to-install latency by roughly 74%. It uploaded 97 tiles and evicted 64 in both runs, close to V0.4's 96 and 62. GPU frame time improved, and p95 wall-clock intervals stayed around 37 ms at the 30 Hz target. This run provides no evidence of a consistent total CPU reduction. The process also retained more physical memory after GPU release, even though exact GPU buffers stayed under 120 MiB. The source of the residual allocation requires profiling. These runs do not establish 60 Hz performance.

[Mountain comparison](../../screenshots/hybrid-streaming/mountain-comparison.jpg) · [V0.4 motion](../../screenshots/hybrid-streaming/before-motion.mp4) · [Paced hybrid motion](../../screenshots/hybrid-streaming/after-motion.mp4) · [Extended exact motion](../../screenshots/hybrid-streaming/exact-motion.mp4)

[Packaged hybrid](../../screenshots/hybrid-streaming/desktop-hybrid.png) · [Packaged extended exact](../../screenshots/hybrid-streaming/desktop-exact.png)

The local app bundle passed signature verification and displayed both modes. The hybrid preview was left open for review. All nine checksums matched for the original world files used by the experiment.

## Exact-face merging

The optional exact survey pairs consecutive opaque triangles and checks full-block UV coverage and orientation, axis alignment, unit bounds, uniform material, vertex tint, AO and both baked light values. It counts compatible contiguous faces across one tangent inside the same tile. These runs are an estimate for a repeat-aware exact quad path. No production exact geometry is modified.

The [survey](exact-merge-survey.json) identified about 300,000 eligible quads and 88,000 compatible seams. A repeat-aware merge along that single direction could remove around 176,000 triangles, about 2.2% of the 8.19M-triangle extended exact export. This estimate keeps material, tint and baked lighting boundaries intact. It excludes other pairing orders and additional merge directions.

## Local review

Use the app's existing renderer override to preview hybrid. Extended exact remains a local comparison mode while evaluating a Cinematic preset. The default still uses the previous shipping renderer while the CPU, resource-release and shoreline motion results are being evaluated.

```sh
open -na "$PWD/src-tauri/target/release/bundle/macos/Strata.app" --env STRATA_LOD=hybrid
open -na "$PWD/src-tauri/target/release/bundle/macos/Strata.app" --env STRATA_TERRAIN=extended
```
