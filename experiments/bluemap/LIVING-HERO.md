# Living Hero V0.1

Strata displays the Forever World Overworld behind the desktop interface. The launcher switches between overview, orbit exploration, and simulated entry without reloading the map or replacing the WebGL context. The overview retains the real screenshot gallery and reads the Minecraft version, game mode, and last-played date from the local save metadata.

## Renderer and visual treatment

BlueMap 5.29 produced 1,023 detailed mesh tiles for X 0–1023 and Z −768–255. Strata reuses BlueMap’s PRBM decoder, map and tile loaders, vertex and fragment shaders, texture animation, and low-detail height textures. The viewer evaluation found that the stock web app also ran its own UI, camera address handling, and marker polling. The implementation uses the separable renderer modules directly with Three.js r186 inside the existing React and Tauri window. [BlueMap 5.29 release](https://github.com/BlueMap-Minecraft/BlueMap/releases/tag/v5.29)

The high-detail layer preserves BlueMap’s baked ambient occlusion, directional shading, block light, and vanilla textures. The Strata lighting pass adds warm directional light, a procedural sky gradient, and distance haze coordinated with the background sky. The procedural shader affects the sky and shading. Terrain, structures, textures, and block models come from the save and installed game assets. Water uses BlueMap’s textured and animated rendering. It lacks the in-game shader pack’s reflections and refraction. Shadow maps, cloud simulation, and Minecraft post-processing are outside this rendering approach.

The renderer streams a roughly 352-block detailed neighborhood and uses the first BlueMap heightfield level for more distant terrain. Atmosphere softens the transition. At extreme orbit angles the edge of the bounded render and lower-detail distant silhouettes can still be visible. Strata waits for the opening settlement tiles before the artwork crossfade. The vendored spiral traversal includes the final outer row so the preload covers the full requested window.

## Camera and saved position

The player record contains position `515.47, 65.00, −273.30`, dimension `minecraft:overworld`, yaw `−0.73°`, and pitch `49.95°`. The saved position is beneath a roof. The entry route moves over the water toward the settlement and stops at the outdoor camera position `515.34, 65.62, −283.30`, about 10 blocks north of the saved position. It uses the saved yaw and limits the pitch to keep the view readable. Across 1,001 samples from each of five overview drift offsets, the entry kept at least 1.62 blocks above the sampled surface. Missing coordinates, an unavailable dimension, or the absence of a clear route select a settlement overlook with an explanation in the final state. Clearance is based on saved column heights, so it favors outdoor flight and cannot validate arbitrary indoor routes.

The renderer suspends frame submission when the window loses focus, becomes hidden, or opens an artwork dialog. Static artwork keeps the in-game screenshot visible and defers renderer initialization when chosen at startup. Reduced motion holds the overview camera and skips cinematic camera transitions. Both settings persist locally.

`EntryProgress` in [camera.ts](../../src/hero/camera.ts) separates animation progress from a launch engine. The preview uses a timed implementation. A real launch coordinator would supply readiness gates, report failure and cancel independently, and allow the camera to settle while game startup finishes. Hand-off to the Minecraft window would require a verified first frame and process/window lifecycle integration.

## Desktop measurements

Measured in the signed release app on an Apple M5 Mac with 24 GB of unified memory and a 1,240 × 710 logical-pixel window.

| Measurement | Observed |
| --- | ---: |
| Open command to visible native window | 0.49 s |
| Renderer initialization to settlement ready | 0.58 s |
| Active overview cadence | 29.1 fps |
| CPU time submitting a frame | 3.08 ms/frame |
| Triangles submitted in the sampled frame | 823,988 |
| Combined physical footprint | 756 MB |

The startup timer begins when the renderer is constructed and ends when the opening detail tiles are ready. Frame rate measures submitted frames, and the CPU submission time excludes GPU completion time. macOS `footprint` reported 26 MB for Strata, 619 MB for WebKit WebContent, and 111 MB for the WebKit GPU service. A four-second minimized sample recorded no measurable CPU-time increase across those processes.

The native recording shows the overview, exploration, the return to overview, and the simulated entry. A separate native capture verifies the 800 × 560 window layout. A supplemental interaction run verified cancellation, camera reset, artwork fallback, and reduced-motion entry. Checksums matched for the source level, player record, copied regions, and game JAR.

- [Native overview](../../screenshots/living-hero/overview.png)
- [Native Explore mode](../../screenshots/living-hero/explore.png)
- [Native approach](../../screenshots/living-hero/approach.png)
- [Simulated game-ready state](../../screenshots/living-hero/game-ready.png)
- [Native compact window](../../screenshots/living-hero/compact.png)
- [Native rendering diagnostics](../../screenshots/living-hero/diagnostics.png)
- [Native interaction recording](../../screenshots/living-hero/living-hero.mp4)

## Reproduce the local assets

Pass the original world directory, the installed 26.3 client JAR, and Java 25. The renderer copies the needed input files to a fresh local run directory. For the export step, install `nbtlib` in a Python virtual environment.

```sh
experiments/bluemap/render.sh "/path/to/Forever World" "/path/to/26.3-client.jar" "/path/to/java" --living-hero
python experiments/bluemap/export_living_hero.py "/path/to/Forever World" \
  experiments/bluemap/run/render.XXXXXX/web/maps/overworld public/world/forever
```

The export adds the tile manifest, verified save metadata, and clearance data. The app bundles the resulting local assets and reads them through Tauri’s asset origin. It runs with no Java process, map server, or live access to the game installation.
