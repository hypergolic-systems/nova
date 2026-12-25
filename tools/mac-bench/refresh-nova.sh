#!/usr/bin/env bash
# Builds Nova as it is at a commit, here, and makes ~/ksp-bench/nova on the
# bench Mac of it:
#   tools/mac-bench/refresh-nova.sh <commit or branch> [install name, default nova]
# A checkout of its own (.worktrees/terrain-mini-src, committed files only) is
# built: the mod, Waterfall, the terrain library and the server for an Intel
# Mac (cargo-zigbuild), the shader bundle (Unity). The test driver is this
# checkout's. The install is a clone of the Mac's `stock` and replaces the
# one of that name. No KSP may run on the Mac.
set -euo pipefail
commit=${1:?usage: refresh-nova.sh <commit> [install]} install=${2:-nova}
[[ $install =~ ^nova[a-z0-9-]*$ ]] || { echo "an install of Nova is named nova...: $install" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
main=$(cd "$(git -C "$root" rev-parse --path-format=absolute --git-common-dir)/.." && pwd)
src=${MAC_BENCH_SRC:-$main/.worktrees/terrain-mini-src}
mac=${MAC_BENCH_HOST:?set it to the bench Mac, as ssh takes it: user@address}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6} MACOSX_DEPLOYMENT_TARGET=11.0

ssh -o BatchMode=yes "$mac" 'if pgrep -x KSP > /dev/null; then echo "a KSP runs on the Mac: stop it first" >&2; exit 1; fi'
commit=$(git -C "$root" rev-parse --verify "$commit^{commit}")
[ -e "$src/.git" ] || git -C "$main" worktree add --detach "$src" "$commit"
git -C "$src" checkout -q --detach "$commit"
git -C "$src" submodule update --init external/waterfall
echo "building $(git -C "$src" log -1 --format='%h %s')"
(
  cd "$src"
  just client-build > /dev/null
  just client-waterfall-build > /dev/null
  uvx --from cargo-zigbuild --with ziglang cargo-zigbuild build --release -p nova-terrain-ffi -p nova-server --target x86_64-apple-darwin
  bundle=target/terrain-shaders/bundles/macos/nova-terrain
  # Unity takes minutes: only for other sources than the last bundle's.
  sources=$(git rev-parse HEAD:tools/terrain-shaders; git rev-parse -q --verify HEAD:tools/gas-giant || true)
  if [ ! -f "$bundle" ] || [ "$(cat target/terrain-shaders/built-from 2> /dev/null)" != "$sources" ]; then
    rm -f target/terrain-shaders/built-from
    tools/terrain-shaders/build.sh
    echo "$sources" > target/terrain-shaders/built-from
  fi
)
just --justfile "$root/justfile" test-driver-build > /dev/null

stage=$src/target/mac-bench-stage
rm -rf "$stage"
nova=$stage/GameData/Nova
mkdir -p "$nova/bin" "$nova/Parts" "$stage/GameData/NovaTestDriver"
cp "$src"/plugins/Nova.Client/build/{Nova.Client,0Harmony}.dll "$src/plugins/Nova.Client.Waterfall/build/Nova.Client.Waterfall.dll" "$nova/"
cp "$src/plugins/Nova.Client/build/protobuf-net.dll" "$nova/0protobuf-net.dll"
cp "$src/plugins/Nova.Client/build/Mono.CSharp.dll" "$nova/0Mono.CSharp.dll"
cp "$src/target/x86_64-apple-darwin/release/libnova_terrain_ffi.dylib" "$nova/libNovaTerrain.dylib"
cp "$src/target/x86_64-apple-darwin/release/nova-server" "$nova/bin/"
cp "$src/target/terrain-shaders/bundles/macos/nova-terrain" "$nova/"
# The sea's bundle, the lava's, the caves', the air's and Jool's, where the commit has them.
if [ -f "$src/tools/terrain-shaders/unity/Assets/Nova/Sea.shader" ]; then cp "$src/target/terrain-shaders/bundles/macos/nova-sea" "$nova/"; fi
if [ -f "$src/tools/terrain-shaders/unity/Assets/Nova/Lava.shader" ]; then cp "$src/target/terrain-shaders/bundles/macos/nova-lava" "$nova/"; fi
if [ -f "$src/tools/terrain-shaders/unity/Assets/Nova/CaveGlow.shader" ]; then cp "$src/target/terrain-shaders/bundles/macos/nova-cave" "$nova/"; fi
if [ -f "$src/tools/terrain-shaders/unity/Assets/Nova/GlobeAir.shader" ]; then cp "$src/target/terrain-shaders/bundles/macos/nova-air" "$nova/"; fi
if [ -d "$src/tools/gas-giant" ]; then cp "$src/target/gas-giant/bundles/macos/nova-jool" "$nova/"; fi
cp -R "$src/data" "$nova/Data"
for d in "$src"/parts/*/; do
  case $(basename "$d") in build | defs | nova_parts | tests) ;; *) cp -R "$d" "$nova/Parts/" ;; esac
done
cp -R "$src/external/waterfall/GameData/Waterfall" "$stage/GameData/Waterfall"
cp "$src/external/waterfall/Source/Waterfall/bin/Release/net4.8/Waterfall.dll" "$stage/GameData/Waterfall/Plugins/"
cp "$root/plugins/Nova.TestDriver/build/Nova.TestDriver.dll" "$stage/GameData/NovaTestDriver/"
git -C "$src" log -1 --format='%H %ad %s' > "$stage/nova-commit.txt"
(cd "$stage" && sha256sum GameData/Nova/{Nova.Client.dll,libNovaTerrain.dylib,nova-terrain,bin/nova-server}) | tee -a "$stage/nova-commit.txt"

ssh -o BatchMode=yes "$mac" "set -e; cd ~/ksp-bench/installs.noindex; rm -rf '$install'; cp -c -R stock '$install'; rm -rf '$install'/saves/nova-harness* '$install'/GameData/NovaTestDriver; ln -sfn 'installs.noindex/$install' '../$install'"
rsync -a "$stage/" "$mac:ksp-bench/installs.noindex/$install/"
echo "installed: ~/ksp-bench/$install"
