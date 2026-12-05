#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 3 && ( $# != 4 || ${4:-} != --living-hero ) ]]; then
  printf 'Usage: %s WORLD_DIRECTORY MINECRAFT_26_3_CLIENT_JAR JAVA_EXECUTABLE [--living-hero]\n' "$0" >&2
  exit 2
fi

world=$(cd "$1" && pwd -P)
client=$(cd "$(dirname "$2")" && pwd -P)/$(basename "$2")
java=$(cd "$(dirname "$3")" && pwd -P)/$(basename "$3")
experiment=$(cd "$(dirname "$0")" && pwd -P)
regions=dimensions/minecraft/overworld/region
region_files=(r.0.-1.mca r.1.-1.mca)
bounds='min-x: 384, max-x: 639, min-z: -400, max-z: -145'
heap=3G
if [[ ${4:-} == --living-hero ]]; then
  region_files=(r.{0,1}.{0,-1,-2}.mca)
  bounds='min-x: 0, max-x: 1023, min-z: -768, max-z: 255'
  heap=4G
fi

for file in "$world/level.dat" "$client"; do
  [[ -f "$file" ]] || { printf 'Missing input: %s\n' "$file" >&2; exit 1; }
done
for region in "${region_files[@]}"; do
  [[ -f "$world/$regions/$region" ]] || { printf 'Missing region: %s\n' "$region" >&2; exit 1; }
done

[[ -x "$java" ]] || { printf 'Java executable unavailable: %s\n' "$java" >&2; exit 1; }
mkdir -p "$experiment/run"
run=$(mktemp -d "$experiment/run/render.XXXXXX")
printf 'Render directory: %s\n' "$run"
cd "$run"

mkdir -p "world/$regions" data
cp -p "$world/level.dat" world/
for region in "${region_files[@]}"; do
  cp -p "$world/$regions/$region" "world/$regions/"
done
cp -p "$client" data/minecraft-client-26.3.jar

curl -fLsS https://github.com/BlueMap-Minecraft/BlueMap/releases/download/v5.29/bluemap-5.29-cli.jar -o bluemap-cli.jar
mkdir -p config/maps config/storages
cat > config/storages/file.conf <<'CONFIG'
storage-type: file
root: "web/maps"
compression: gzip
CONFIG
cat > config/core.conf <<'CONFIG'
accept-download: false
data: "data"
render-thread-count: 4
scan-for-mod-resources: false
metrics: false
CONFIG
cat > config/webapp.conf <<'CONFIG'
webroot: "web"
use-cookies: false
client-decompression: true
start-location: "overworld:512:73:-272:232:0.35:0.62:0:0:perspective"
CONFIG
cat > config/maps/overworld.conf <<CONFIG
world: "world"
dimension: "minecraft:overworld"
name: "Forever World"
start-pos: { x: 512, z: -272 }
sky-color: "#7dabff"
ambient-light: 0.1
remove-caves-below-y: 55
cave-detection-ocean-floor: -5
render-mask: [
  { $bounds }
]
storage: "file"
CONFIG

"$java" "-Xmx$heap" -jar bluemap-cli.jar -c config --mc-version 26.3 -rgs -m overworld -l ./render.log
printf '\nServe the local map with:\npython3 -m http.server 8113 --bind 127.0.0.1 --directory %q\n' "$run/web"
