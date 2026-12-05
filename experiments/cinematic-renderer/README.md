# Cinematic Renderer V0.1

The existing Rust/wgpu terrain renderer draws the bundled Forever World export. The macOS Tauri host still presents through its Metal surface beneath the React interface. It retains the existing camera controls, UI and screenshot fallback. Golden hour is the launcher default.

## Matched views

The standalone captures use the same 1240 × 710 scene, overview camera, detail tile set, 4× MSAA and still animation frame. The desktop captures use the same camera and UI mask in the signed Tauri app.

- [Terrain comparison](../../screenshots/cinematic-renderer/lighting-comparison.jpg)
- [Desktop comparison](../../screenshots/cinematic-renderer/desktop-comparison.jpg)

## Rendering

- A time-of-day sun vector drives directional lighting and an orthographic shadow map over the settlement. The depth pass uses the actual detailed terrain and alpha-tested cutouts. The world shader uses comparison filtering, receiver bias and a fade at the map boundary. The depth map is cached for a fixed sun angle and rebuilt when the angle changes.
- The enhanced path uses BlueMap's baked vertex AO to attenuate hemispheric skylight. Saved skylight gates sun reach, and saved block light supplies warmer local illumination. The previous directional darkening is omitted in this path to avoid applying it on top of the new sun shading.
- The shader decodes sRGB albedo, shades and applies atmosphere in linear light, rolls highlights through a hue-preserving highlight shoulder and encodes to sRGB for the existing presentation surface. The albedo texture sampler and final translucent blending still operate on encoded values. A linear HDR intermediate would improve mip filtering, resolves and layered water.
- The analytic sky combines a horizon band, sun disk and aureole, and a procedural high cloud layer. Near terrain preserves its contrast. Distance fog softens the edge of the bounded low-detail export. The sky is an approximation without volumetric scattering or cloud shadows.
- Animated materials follow the exported frame order and per-frame Minecraft tick duration. Only the changed texture layers and their precomputed mips are uploaded. Reduced Motion holds the first frame. Interpolated animation metadata uses stepped frames in this version.
- Water is identified by the exported resource names. It keeps the real texture and transparency, with subtle wave normals and Fresnel-weighted reflection of the procedural sky. The renderer does not trace reflections of buildings or apply thickness-based absorption.

I reviewed Photon’s shadow filtering, atmosphere and water-normal implementations. Its shader pack uses its own license agreement. This milestone uses independently written WGSL, with a fixed filter footprint, analytic sky and two simple water waves. [Shadow filtering](https://github.com/sixthsurge/photon/blob/main/shaders/include/lighting/shadows/pcss.glsl) · [Atmosphere](https://github.com/sixthsurge/photon/blob/main/shaders/include/sky/atmosphere.glsl) · [Water normals](https://github.com/sixthsurge/photon/blob/main/shaders/include/surface/water_normal.glsl) · [Photon license](https://github.com/sixthsurge/photon/blob/main/LICENSE)

## Settings

Set these environment variables before launching the native app or probe. Choose an hour from 0 up to 24. The presets are clear daylight (13.25), golden hour (17.15), and blue hour (18.6).

| Variable | Values |
| --- | --- |
| `STRATA_HOUR` | Decimal hours. Takes precedence over the preset. |
| `STRATA_SHADOWS` | `off`, `low` (1024), `medium` (2048, default), `high` (3072). |
| `STRATA_CLOUDS` | `off` disables the cloud layer. |
| `STRATA_WATER` | `off` disables the sky reflection and wave shading. |
| `STRATA_ANIMATION` | `off` freezes textures, waves and clouds. |
| `STRATA_LIGHTING` | `legacy` reproduces the previous lighting treatment. |

From the Strata directory:

```sh
STRATA_HOUR=16.5 STRATA_SHADOWS=high ./experiments/native-renderer/run-native.sh --grade amber
open -na "$PWD/src-tauri/target/release/bundle/macos/Strata.app" --env STRATA_HOUR=18.6
```

## Performance

Two 120-frame runs per variant on Apple M5 Metal, scheduled at 60 Hz, at 1240 × 710 and 4× MSAA. The second run reverses the test order. Values are the median across runs. The scope covers the native world render pass. The rebuild row spans both the shadow depth and world pass. The window compositor and React UI are outside these measurements.

| Variant | GPU p50 (ms) | GPU p95 (ms) | CPU submit p50 (ms) | CPU per core |
| --- | ---: | ---: | ---: | ---: |
| Previous Amber | 5.63 | 8.72 | 0.42 | 4.6% |
| Full cinematic | 5.39 | 8.46 | 0.55 | 6.6% |
| Shadows off | 5.02 | 8.48 | 0.67 | 7.6% |
| Water shading off | 4.62 | 9.17 | 0.72 | 7.3% |
| Cloud layer off | 5.39 | 8.59 | 0.71 | 7.0% |
| Animation off | 5.17 | 9.20 | 0.42 | 4.6% |
| Shadow rebuild every frame | 6.37 | 13.27 | 0.71 | 8.3% |

Small differences change with run order and GPU clock behavior. The ablations cover cached depth sampling, sky reflection shading, cloud noise and animated uploads. The legacy row compares the combined AO, lighting, exposure and atmosphere changes. Animated uploads contribute to CPU submission and are outside the render-pass GPU timestamp. The rebuild stress case deliberately bypasses the normal shadow cache. These results characterize the probe and do not establish a sustained desktop presentation rate.

Raw runs are beside this document and in the `repeat/` folder.

## Next rendering work

Prioritize a linear scene-color target and terrain-aware water reflection over more sky effects. Capture profiling traces during the saved-position approach before adding cascaded shadows. A future larger streamed export should provide wider distant shadow coverage, and animation interpolation should preserve Minecraft’s exported interpolation flag. The current fixed-extent shadow map covers the settlement and detailed casters. Distant geometry and translucent surfaces do not cast into it.
