# Strata native renderer experiment

A standalone Rust/wgpu renderer for the existing local Forever World export. The winit window renders through Metal on this Mac. The viewer runs directly from local geometry and textures. The WebKit harness is a separate measurement tool for the unchanged Living Hero renderer.

From the Strata root:

```sh
./experiments/native-renderer/run-native.sh
```

Drag to orbit, scroll to zoom, press **1** or **R** to restore the overview, **2** to see the waterfront, and **Escape** to close. The experiment owns its own window and draws only when requested. The assets are already present in this workspace. To regenerate them from a local Minecraft install and a copy of the save, follow the existing [Living Hero export instructions](../bluemap/LIVING-HERO.md#reproduce-the-local-assets).

- [BlueMap source audit and renderer/UI architecture](ARCHITECTURE.md)
- [Measured comparison and limitations](BENCHMARKS.md)
- [Matched screenshot comparison](evidence/comparison.png)

## Reproduce the benchmark

Use the release build, close other test renderers, and keep the WKWebView benchmark window visible during repeated 30 Hz runs.

```sh
mkdir -p experiments/native-renderer/run
./experiments/native-renderer/run-native.sh --benchmark --frames 150 --camera overview \
  --snapshot experiments/native-renderer/run/native-overview.png
python3 experiments/native-renderer/baseline/run.py --camera overview --frames 150 \
  --output experiments/native-renderer/run/webkit-overview.json \
  --snapshot experiments/native-renderer/run/webkit-overview.png
```

Use `--camera waterfront` for the second shot. The browser baseline uses the existing Living Hero TypeScript renderer through a tiny native WKWebView host, with a temporary loopback server and no dashboard overlay. The host closes itself when the run is done. Use `--skip-context-loss` if the optional WebKit context-loss probe holds up teardown. Observations through the frame run are written as each phase completes.

On a Mac with Xcode installed, the optional trace attaches to that run’s WebKit GPU helper. Keep raw trace files local, as Instruments can include process identifiers for other GPU clients. The summary filters to the selected helper PID.

```sh
python3 experiments/native-renderer/baseline/run.py --camera overview --hz 1 --frames 13 \
  --skip-context-loss --output experiments/native-renderer/run/webkit-traced.json \
  --snapshot experiments/native-renderer/run/webkit-traced.png \
  --trace experiments/native-renderer/run/webkit-gpu.trace

export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
trace_dir=experiments/native-renderer/run
for schema in metal-command-buffer-frame-assignment metal-gpu-intervals; do
  xcrun xctrace export --input "$trace_dir/webkit-gpu.trace" \
    --xpath "/trace-toc/run[@number='1']/data/table[@schema='$schema']" \
    --output "$trace_dir/$schema.xml"
done
python3 experiments/native-renderer/baseline/trace_summary.py \
  "$trace_dir/metal-command-buffer-frame-assignment.xml" "$trace_dir/metal-gpu-intervals.xml" WEBKIT_GPU_PID
```

The attachment command prints the GPU process ID. Use the native `--hz 1 --frames 10` run for the companion passive-cadence measurement. `--no-cull` and `--survey-greedy` expose the bounds-culling comparison and the conservative face survey.

## Licenses and local data

Preserve the [BlueMap MIT text](licenses/BlueMap-MIT.txt) and [PRBM/PRWM attribution](licenses/PRBM-attribution-MIT.txt) alongside the corresponding work. The comparison harness also uses [Three.js](licenses/Three-MIT.txt) and [Vue](licenses/Vue-MIT.txt). The wgpu license texts are under [licenses](licenses/). Rust dependencies are resolved from the lockfile and retain their upstream licenses.

The probe reads the world-derived geometry and textures already on disk. Build scripts fetch no Minecraft assets and the experiment ships no client JAR, resource pack, player data or world files. Captures, profiling traces and locally generated meshes should stay local unless the rights for their contents have been confirmed.
