# V0.6 Independent Minecraft launching

Project Lattice imports the original Modrinth profile into its own storage, resolves vanilla and Fabric metadata, verifies downloaded or imported files against publisher hashes, selects native Java, and starts and owns the Java process. The Modrinth desktop application is not used at runtime. A first import reads the source metadata database in immutable mode and copies the selected world's files and mod content. It excludes session locks, launcher credentials, hooks and other instances. [Mojang version manifest](https://piston-meta.mojang.com/mc/game/version_manifest_v2.json) · [Fabric 26.3 loader profile](https://meta.fabricmc.net/v2/versions/loader/26.3/0.20.1/profile/json)

## Account registration

1. Register a Project Lattice-owned public desktop client that accepts personal Microsoft accounts in Microsoft Entra. Enable public client flows for device sign-in. [Microsoft desktop application registration](https://learn.microsoft.com/en-us/entra/identity-platform/scenario-desktop-app-registration) · [Device authorization grant](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-device-code)
2. Submit the client ID for Minecraft Java game-service review and wait for approval. Entra registration alone does not grant Minecraft Services access. The review link redirects to Microsoft Forms. [Mojang game-service review](https://help.minecraft.net/hc/en-us/articles/16254801392141-New-Java-Edition-Game-Service-API-Review-or-Application-Process) · [Review form](https://aka.ms/mce-reviewappid)
3. Launch Project Lattice with the approved public client ID configured as `STRATA_MICROSOFT_CLIENT_ID`. Press Play, open the Microsoft page from the sign-in prompt and enter its displayed code. Project Lattice exchanges the Microsoft authorization for Xbox and Minecraft tokens, checks Java Edition entitlement and reads the Minecraft profile. The current session is held in memory. It does not require a client secret.

For a local packaged app, use these commands from the Project Lattice root. Replace the example identifier with the approved public ID.

```sh
app="$PWD/src-tauri/target/release/bundle/macos/Project Lattice.app"
open -na "$app" --env STRATA_MICROSOFT_CLIENT_ID=00000000-0000-0000-0000-000000000001
```

Missing configuration blocks Play with an explanation. A Minecraft Services 403 also stops the launch. Project Lattice has no bundled third-party client ID, no cross-launcher credential import and no unauthenticated gameplay mode. The token is sent through an anonymous pipe to Java's argument-file reader and is redacted from the Project Lattice process log. Game components and mods still run in the same JVM as the authenticated client.

## Installed game and profiles

For a clean vanilla test, also use `--env STRATA_VANILLA_VERSION=26.3`. This selects a separate Project Lattice-managed vanilla instance. Create a new world from the Minecraft title screen. Launch again without that override to use the imported Fabric profile. The usual Play option requests the copied Forever World directory. Settings can select the title screen or supply a Quick Play server address. Version metadata determines whether a requested Quick Play argument is available. [Minecraft Quick Play](https://feedback.minecraft.net/hc/en-us/articles/14594878948237-Minecraft-Java-Edition-Snapshot-23w14a)

Project Lattice supports modern structured version metadata. It selects a Java runtime already installed at the required major version and native architecture, or copies and validates the matching runtime from the source installation. Set `STRATA_JAVA` to override the executable. The source installation can be removed once the import and runtime preparation have finished. Project Lattice keeps game data under `~/Library/Application Support/app.strata.launcher/minecraft`. The vanilla test instance and the imported Fabric instance have separate game directories. Asset and library caches are shared within Project Lattice. Java is selected or imported rather than downloaded automatically. The original profile is selected by `STRATA_MODRINTH_ROOT`, `STRATA_MODRINTH_PROFILE` and `STRATA_MODRINTH_WORLD` when an import is needed.

## Handoff without a companion mod

The existing camera starts its clearance-aware approach when the owned Java process begins initialization. The overview controls fade, and the terrain renderer stays active. Signing in and downloading files keep the regular launcher visible. A usable on-screen Java window, a known world-prompt or failure log, or the local-player join log ends the approach immediately. If macOS does not expose the window, the launcher stops covering it after 18 seconds. The camera can finish early and hold its last view, or be interrupted as soon as Minecraft is available. Project Lattice releases the GPU scene at handoff and restores the Living Hero when the process exits.

Window bounds and ownership identify a Java window. They cannot distinguish a Mojang splash screen, loading terrain, a mod overlay or every confirmation screen. On this path, the first usable game window may appear before gameplay. macOS fullscreen Spaces and foreground-app restrictions can also take over stacking despite the launcher's request. An integrated-server join line can verify a local-world transition. Without a mod, the launcher has no authoritative first-rendered-gameplay frame and no reliable readiness signal for every remote server. The status display separates a visible window from local gameplay readiness.

## Experimental settings and original datapacks

The imported client is 26.3 with Fabric 0.20.1. The client declares data-pack format 121. Several copied archives, including the older Vanilla Tweaks packs and BlazeandCave, declare a maximum of 88. During V0.5, registry errors implicated legacy loot-table and advancement data. Double Shulker Shells also referenced a More Mob Heads loot table after that older pack was moved in the V0.5 test copy. V0.6 imports from the original profile, so these archives are present in the new copy. It does not disable them or dismiss the experimental-settings confirmation. The save's top-level enabled-feature field did not itself establish which pack or mod triggered the confirmation. A new authenticated Fabric run is needed to reproduce and diagnose the current load outcome.

## Verification and remaining gate

The vanilla 26.3 install test ran first. The Fabric 0.20.1 import then prepared successfully using publisher metadata and verified launch arguments for both the copied world and a server. Owned child-process tests covered pipe argument handling, cancellation, clean and nonzero exits, and readiness log classification. Java was exercised directly through the pipe for a clean command and a deliberately invalid JVM flag. Neither test runs unauthenticated Minecraft gameplay.

The client registered under the Strata name was tested on December 4, 2026. Microsoft OAuth device authorization and token exchange, Xbox Live authentication, and XSTS authorization succeeded. Minecraft Services rejected `POST /authentication/login_with_xbox` with HTTP 403 and the message `Invalid app registration, see https://aka.ms/AppRegInfo for more information`. This identifies a Minecraft Services registration rejection after successful Entra and Xbox sign-in. The response does not disclose the status of the previous review submission. Ownership and profile retrieval require a Minecraft Services token, so this run could not reach either check. The diagnostics log records stage results and recognized service error codes and messages. It excludes account credentials, tokens and device codes.

Independent authenticated gameplay, the live Play-to-gameplay handoff, and its recording remain unverified. V0.5 gameplay recordings and screenshots belong to the earlier launcher-delegation architecture.
