# Forever World rendering experiment

BlueMap 5.29 rendered a 256 × 256-block Overworld window from the Minecraft Java 26.3 save (data version 5023). The bounds are X 384 through 639 and Z −400 through −145, centered near the last saved Overworld player position. The result includes the settlement, fields, bridges, and surrounding water. The detailed layer contains 81 compressed 3D tile files. The repeat render took about 14 seconds after loading resources.

- [Overview](evidence/forever-world-bluemap.png)
- [Settlement detail](evidence/settlement-detail.png)
- [BlueMap release with 26.3 support](https://github.com/BlueMap-Minecraft/BlueMap/releases/tag/v5.29)

The run copied `level.dat`, two Overworld region files, and the installed Minecraft client JAR into an isolated directory. BlueMap used the copied Java Edition block models, textures and block states, with the Modrinth Java 25 runtime. Source checksums matched before and after the repeat run. The experiment used vanilla assets. It does not attempt to reproduce in-game shaders or verify the appearance of modded blocks.

## Engine review

| Engine | Finding |
| --- | --- |
| [BlueMap](https://github.com/BlueMap-Minecraft/BlueMap/releases/tag/v5.29) | Verified 26.3 save loading and textured 3D geometry in its standalone CLI and WebGL viewer. |
| [The Minecraft Overviewer](https://github.com/overviewer/Minecraft-Overviewer) | Renders isometric image tiles and is unmaintained. |
| [Dynmap](https://github.com/webbukkit/dynmap) | Primarily a server-side mapping plugin. It would require a separate server for this workflow. |

## Reproduce locally

From the Strata root, pass the world folder, the installed 26.3 client JAR and a Java executable. The script creates a new local run directory each time, uses the supplied assets, and prints the command to serve the output on loopback.

```sh
experiments/bluemap/render.sh "/path/to/Forever World" "/path/to/26.3-client.jar" "/path/to/java"
```

Open [the local viewer](http://127.0.0.1:8113/) after starting the server. All render data stays under the experiment directory, separate from the Strata build.
