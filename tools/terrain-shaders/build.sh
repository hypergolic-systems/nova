#!/usr/bin/env bash
# The terrain shader and its textures, as AssetBundles for KSP.
#
#   build.sh            textures if they are missing or old, then the three bundles
#   build.sh test       the shader's tests, on a Linux bundle built first
#   build.sh draw [names]  the views of views.sh, or those named, to tmp/terrain-shaders/*.png
#   build.sh textures   make the textures again
#   build.sh sea        the sea's three bundles alone (bundles makes them too)
#   build.sh sea-test, sea-draw    as test and draw, for the sea
#   build.sh lava, lava-test, lava-draw    and for the lava
#
# Bundles: target/terrain-shaders/bundles/{linux,macos,windows}/nova-terrain,
# each holding "Terrain" (Shader), "Albedo" and "Normal" (Texture2DArray).
# Unity runs only through its own CLI; sources are copied to target/ first, so
# that it writes nothing beside them. test and draw need an OpenGL display
# (default :1) and open no window; so does the lava's skin, the first time.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/target/terrain-shaders"
project="$out/project"
export NOVA_TEXTURES="$out/textures" NOVA_VIEWS="$root/tmp/terrain-shaders"
# Libraries Unity 2019.4 wants and Ubuntu 24.04 lacks.
unity_libs="$HOME/Unity/compat/lib"

unity() { # method, and the editor's own arguments
  local method=$1 log="$out/$1.log" rc=0
  shift
  mkdir -p "$project"
  # An old "finished" must not count.
  rm -f "$log"
  rsync -a --delete --exclude /Library --exclude /Bundles --exclude /Temp --exclude /Logs \
    --exclude '*.meta' --exclude '/Assets/Nova/*.asset' "$here/unity/" "$project/"
  # The client's own waves, which the sea's shaders are tested against.
  mkdir -p "$project/Assets/Client"
  cp "$root"/plugins/Nova.Client/{Viewer/Math,Planet/PatchTree,Planet/ReliefFrame,Planet/GroundChanges,Planet/SeaWaves,Planet/LavaFlow,Planet/LavaMeshes}.cs "$project/Assets/Client/"
  LD_LIBRARY_PATH="$unity_libs" DISPLAY="${DISPLAY:-:1}" /usr/bin/unity --no-banner --non-interactive run "$project" \
    --editor-version 2019.4.18f1 --timeout 1500 --log-file "$log" --no-tail -- "$@" -executeMethod "$method" || rc=$?
  grep -E '^NOVA|error CS|[Ss]hader error' "$log" | awk '!seen[$0]++' || true
  # Unity builds a bundle around a shader that does not compile.
  if [ "$rc" != 0 ] || ! grep -q '^NOVA finished' "$log" || grep -q '[Ss]hader error' "$log"; then
    echo "failed ($rc): see $log" >&2
    exit 1
  fi
}

textures() { uv run -q "$here/make_textures.py" "$NOVA_TEXTURES"; }
fresh_textures() { # the last file it writes is older than the script, or missing
  if [ ! "$NOVA_TEXTURES/13-scrub-normal.png" -nt "$here/make_textures.py" ]; then textures; fi
}

view() { # name planet sun-height sun-bearing morph haze/km, then terrain-export's arguments
  local name=$1 planet=$2 set="$3 $4 $5 $6"
  shift 6
  [ -z "$ONLY" ] || [[ " $ONLY " == *" $name "* ]] || return 0
  "$here/export/target/release/terrain-export" "$planet" "$@" -o "$NOVA_VIEWS/$name.bin" ${RELIEF---relief}
  echo "$name $planet $set ${SIZE:-1280 720} ${FOV:-55}" >> "$NOVA_VIEWS/views.txt"
}

sea_bundles() {
  unity SeaBuild.Bundles -nographics
  for p in linux macos windows; do
    install -D "$project/Bundles/sea-$p/nova-sea" "$out/bundles/$p/nova-sea"
  done
}
sea_view() { # name sun-height sun-bearing haze/km instants, then terrain-export's arguments
  local name=$1 set="$2 $3 0 $4 1280 720 $5"
  shift 5
  "$here/export/target/release/terrain-export" Kerbin "$@" -o "$NOVA_VIEWS/$name.bin"
  echo "$name Kerbin $set" >> "$NOVA_VIEWS/sea-views.txt"
}

lava_skin() { # its two pictures, drawn on the display if missing or old
  local from="$here/unity/Assets/Editor/LavaCrust.shader"
  if [ ! "$NOVA_TEXTURES/lava-relief.png" -nt "$from" ]; then unity LavaBuild.Skin -force-glcore; fi
}
lava_bundles() {
  lava_skin
  unity LavaBuild.Bundles -nographics
  for p in linux macos windows; do
    install -D "$project/Bundles/lava-$p/nova-lava" "$out/bundles/$p/nova-lava"
  done
}
lava_view() { # as sea_view
  local name=$1 set="$2 $3 0 $4 1280 720 $5"
  shift 5
  [ -z "$ONLY" ] || [[ " $ONLY " == *" $name "* ]] || return 0
  "$here/export/target/release/terrain-export" Kerbin "$@" -o "$NOVA_VIEWS/$name.bin"
  echo "$name Kerbin $set" >> "$NOVA_VIEWS/lava-views.txt"
}

case "${1:-bundles}" in
  lava) lava_bundles ;;
  lava-test) lava_skin; unity LavaBuild.Test -force-glcore ;;
  lava-draw) # and the names of those to draw, else all
    shift
    ONLY="$*"
    cargo build --release --quiet --manifest-path "$here/export/Cargo.toml"
    mkdir -p "$NOVA_VIEWS"
    : > "$NOVA_VIEWS/lava-views.txt"
    source "$here/lava-views.sh"
    lava_skin
    unity LavaBuild.Draw -force-glcore
    ;;
  sea) sea_bundles ;;
  sea-test) unity SeaBuild.Test -force-glcore ;;
  sea-draw)
    cargo build --release --quiet --manifest-path "$here/export/Cargo.toml"
    mkdir -p "$NOVA_VIEWS"
    : > "$NOVA_VIEWS/sea-views.txt"
    source "$here/sea-views.sh"
    unity SeaBuild.Draw -force-glcore
    ;;
  textures) textures ;;
  bundles)
    fresh_textures
    unity Build.Bundles -nographics
    rm -rf "$out/bundles"
    for p in linux macos windows; do
      install -D "$project/Bundles/$p/nova-terrain" "$out/bundles/$p/nova-terrain"
    done
    sea_bundles
    lava_bundles
    ls -l "$out"/bundles/*/nova-terrain
    ;;
  test)
    fresh_textures
    unity Build.Test -force-glcore
    ;;
  draw) # and the names of those to draw, else all
    shift
    ONLY="$*"
    fresh_textures
    cargo build --release --quiet --manifest-path "$here/export/Cargo.toml"
    mkdir -p "$NOVA_VIEWS"
    : > "$NOVA_VIEWS/views.txt"
    source "$here/views.sh"
    unity Build.Draw -force-glcore
    ;;
  *) sed -n '2,13p' "$0"; exit 2 ;;
esac
