# V0.5 Minecraft launching

This document records the earlier Modrinth-delegation milestone. The current app uses the [V0.6 independent launcher](independent-launcher.md).

**Play** opens the isolated copy of Forever World through the installed macOS Modrinth App. In Settings, **Start at the Minecraft title screen** switches to an ordinary instance launch. Strata uses the ordinary launch path for versions it cannot identify as Quick Play compatible. Known versions of Java Edition from 1.20 onward can receive the singleplayer Quick Play request.

## Installed profile and account

The launch audit found that Strata had a simulated camera entry and no authentication provider, Java process manager, or real launch path. V0.5 delegates account sign-in, entitlement, token refresh, version setup and Minecraft execution to Modrinth. On first use, sign into Minecraft in the separate Modrinth session and complete Microsoft’s prompts. Strata checks whether the isolated session is signed in by querying a boolean. Account tokens stay in Modrinth’s private storage. The original credentials, launch hooks, application settings, other saves and synchronization files are excluded from import. [Modrinth launch-link handler](https://github.com/modrinth/code/blob/main/packages/app-lib/src/api/handler.rs) · [Modrinth data-directory resolution](https://github.com/modrinth/code/blob/main/packages/app-lib/src/state/dirs.rs) · [Minecraft Quick Play launch arguments](https://feedback.minecraft.net/hc/en-us/articles/14594878948237-Minecraft-Java-Edition-Snapshot-23w14a)

The source is the installed `minecraf (1)` profile and the `Forever (_) World` folder. The copy lives under `~/Library/Application Support/app.strata.launcher/modrinth/profiles/strata-forever-world` and persists across launches. Strata copies the local mods, selected settings and content, plus downloaded runtime files. It reads original profile metadata using SQLite immutable mode while the original launcher is closed. It skips source symlinks and the old world session lock. Strata uses private storage and its own Modrinth instance ID. Close the regular Modrinth App before starting Play because Modrinth permits one launcher session at a time.

For local development, `STRATA_MODRINTH_ROOT`, `STRATA_MODRINTH_PROFILE`, and `STRATA_MODRINTH_WORLD` select a different source. Profile and world must be single directory names. An existing isolated copy remains tied to its original source. This version is validated against the installed Modrinth 0.24.0 schema. It does not automatically synchronize changes back to Modrinth or reimport an updated source.

## Process lifecycle and readiness

The coordinator reports preparation, sign-in, process start, local-world readiness, datapack failure, normal exit, failure and cancellation. Startup can be cancelled while preparing, signing in or waiting for the Java process. The coordinator tracks the isolated instance through Modrinth’s process table and uses its game and launcher logs to distinguish normal exit and failures. The in-world event requires evidence of an integrated server and a player joining. These are the signals for a future camera handoff. They are coarse log-based signals, and modded or localized messages may differ. A game prompt can require user input even after Java starts.

The launch dialog shows log locations on failure. The coordinator keeps status-only diagnostics at `modrinth/strata-launch.log`. The isolated instance stores Minecraft and Modrinth logs in their usual local locations. While launching or playing, Strata shows screenshot artwork and drops the live scene, swapchain and GPU device. It rebuilds the Living Hero after exit or cancelled setup.

## Test world compatibility

Minecraft 26.3 reported old datapack registry errors on the initial isolated run. The local test copy moved these five archives to `strata-test-disabled-datapacks` beside the copied save: BlazeandCave’s Advancements Pack 1.20.1, VanillaTweaks c211696, Mini Blocks, More Mob Heads, and Double Shulker Shells, which references More Mob Heads. For the copied launcher options, fullscreen was switched off during testing. The source save, source packs and source options are intact. The generic import preserves datapacks. If Minecraft shows its experimental-settings prompt, use **Create Backup and Load** for this test copy.

## Renderer status

Hybrid is the default. Cinematic uses extended exact terrain. Standard, Material-aware, Voxel preview and Static artwork remain available. CPU usage during streaming still exceeds fixed exact terrain on the 30 Hz test. The process can retain physical memory after renderer release even after scene buffers and the swapchain are dropped. Sparse foliage and shoreline geometry can still change at exact-tile evictions. The ocean backdrop fix covers exported water where submerged geometry is missing. See the [hybrid benchmark and motion comparison](../experiments/hybrid-streaming/README.md).

## Local validation on December 4, 2026

Minecraft 26.3 and Fabric 0.20.1 launched from Strata through Modrinth 0.24.0. One startup was cancelled and a retry succeeded. The original incompatible datapacks produced a separately observed world-load failure that Strata surfaced. After repairing the test copy, Quick Play reached Minecraft’s own experimental-settings confirmation. The player created the backup, entered the world, moved about five blocks, saved, and quit. The integrated server logged the join and graceful stop, and the isolated player save recorded the changed position. Modrinth recorded `exitcode=0`; this exact format is covered by the status-parser test.

The final build reached the [Minecraft title screen](../screenshots/real-launch/minecraft-title.png) through the ordinary launch path. The macOS graceful quit request produced `exitcode=0`, Strata reported **Minecraft closed**, and the Living Hero restored its Explore control. Cinematic loaded after switching presets, and the app was left open with Hybrid and Quick Play selected.

The original world’s nine tracked files passed checksum verification. The local Modrinth database and transaction log retained their original modification times. Early read-only audit queries updated SQLite’s shared-memory bookkeeping. The shipped importer uses an immutable SQLite connection to avoid that side effect.
