# Project Lattice

An independent Minecraft Java Edition launcher in development for macOS. Project Lattice renders a live world preview with Rust and wgpu behind a Tauri desktop interface.

![Project Lattice world overview](docs/screenshots/overview.jpg)

- Explore the world with orbit, pan and zoom. Hybrid terrain is the default, with a Cinematic preset for extended detail.
- Import a Modrinth instance into Project Lattice-managed storage. Start vanilla or Fabric directly with Java, with Quick Play support and a cinematic camera approach during startup.

![Forever World waterfront in Hybrid mode](docs/screenshots/terrain.jpg)

## Development

Requires Node.js 24, pnpm 11, Rust stable and the macOS Command Line Tools.

```sh
pnpm install --frozen-lockfile
pnpm dev
```

Run `pnpm build` to package Project Lattice.app. Live terrain requires a local world export in `public/world/forever/`. Bundled artwork provides a static fallback.

## Launch status

Microsoft, Xbox Live and XSTS sign-in passed. Minecraft Services rejected Project Lattice’s app registration. Independent gameplay and the full cinematic handoff remain unverified. [Launcher setup](docs/independent-launcher.md)

Project Lattice is unaffiliated with Mojang or Microsoft.
