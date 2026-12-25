#!/usr/bin/env bash
# The terrain shader and its textures, as AssetBundles for KSP.
#
#   build.sh            textures if they are missing or old, then the three bundles
#   build.sh test       the shader's tests, on a Linux bundle built first
#   build.sh draw [names]  the views of views.sh, or those named, to tmp/terrain-shaders/*.png
#   build.sh textures   make the textures again
# The ground's textures are made from scanned surfaces (prepare_scans.py) where
# the submodule external/nova-assets is checked out, else from noise
# (make_textures.py); with NOVA_GENERATED=1 from noise in any case.
#   build.sh scans      the ground's three bundles alone, to bundles-scans/: stops
#                       if there are no scans. `scans extra` with the layers no
#                       material draws yet
#   build.sh sea        the sea's three bundles alone (bundles makes them too)
#   build.sh sea-test, sea-draw    as test and draw, for the sea
#   build.sh lava, lava-test, lava-draw    and for the lava
#   build.sh cave       the glow in caves (bundles makes it too)
#   build.sh air        the air before a globe (bundles makes it too); air-test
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
    --exclude '*.meta' --exclude '/Assets/Nova/*.asset' --exclude /Assets/Client "$here/unity/" "$project/"
  # The client's own: what the shaders are drawn with and tested against.
  rm -rf "$out/client"
  mkdir -p "$out/client" "$project/Assets/Client"
  cp -p "$root"/plugins/Nova.Client/{Viewer/Math,Planet/PatchTree,Planet/ReliefFrame,Planet/GroundChanges,Planet/SeaWaves,Planet/LavaFlow,Planet/LavaMeshes,Planet/Air,Planet/ShadowFit,Planet/ShadowMaps,Planet/SunShadow}.cs "$root"/plugins/Nova.Client/Planet/Looks/*.cs "$out/client/"
  rsync -a --delete --exclude '*.meta' "$out/client/" "$project/Assets/Client/"
  LD_LIBRARY_PATH="$unity_libs" DISPLAY="${DISPLAY:-:1}" /usr/bin/unity --no-banner --non-interactive run "$project" \
    --editor-version 2019.4.18f1 --timeout 1500 --log-file "$log" --no-tail -- "$@" -executeMethod "$method" || rc=$?
  grep -E '^NOVA|error CS|[Ss]hader error' "$log" | awk '!seen[$0]++' || true
  # Unity builds a bundle around a shader that does not compile.
  if [ "$rc" != 0 ] || ! grep -q '^NOVA finished' "$log" || grep -q '[Ss]hader error' "$log"; then
    echo "failed ($rc): see $log" >&2
    exit 1
  fi
}

scans="$root/external/nova-assets/terrain"
have_scans() { [ -f "$scans/NOTICE.md" ]; }
# -I: they are other people's files, and nothing beside them is to be run.
prepare() { # the scans, to a directory; and prepare_scans.py's options
  local to=$1
  rm -rf "$to"
  uv run -q --no-project --python 3.12 --with numpy==2.1.3 --with scipy==1.14.1 --with pillow==11.0.0 \
    python -I "$here/prepare_scans.py" prepare "$@"
}
# Where the ground's textures are, which are not always the lava's.
if have_scans && [ -z "${NOVA_GENERATED:-}" ]; then
  ground="$out/textures-scans"
else
  ground="$NOVA_TEXTURES"
fi
textures() {
  if [ "$ground" != "$NOVA_TEXTURES" ]; then prepare "$ground"; else uv run -q "$here/make_textures.py" "$ground" "$@"; fi
}
layer_list="$root/plugins/Nova.Client/Planet/Looks/GroundLayer.cs"
fresh_textures() { # those older than what makes them, or missing
  local last from=("$here/make_textures.py" "$layer_list")
  if [ -d "$here/layers" ]; then from+=("$here/layers"); fi
  if [ "$ground" != "$NOVA_TEXTURES" ]; then
    echo "the ground's textures: from the scans in external/nova-assets"
    from+=("$here/prepare_scans.py" "$here/scans.toml" "$scans")
  elif have_scans; then
    echo "the ground's textures: generated, as NOVA_GENERATED asks"
  else
    echo "the ground's textures: generated. For the scanned ones: git submodule update --init --checkout external/nova-assets"
  fi
  if [ "$ground" = "$NOVA_TEXTURES" ]; then textures --stale; return; fi
  # The last it writes has the highest number.
  last=$(ls "$ground"/[0-9]*-normal.png 2>/dev/null | tail -1) || true # none yet
  if [ ! -f "$last" ] || [ -n "$(find "${from[@]}" -type f -newer "$last" -print -quit)" ]; then textures; fi
}
ground_unity() { NOVA_TEXTURES="$ground" unity "$@"; }

# In a build directory of its own: in one shared with the repository's
# workspace (CARGO_BUILD_BUILD_DIR) the two take each other's nova-terrain.
exporter() { CARGO_BUILD_BUILD_DIR="$here/export/target" cargo build --release --quiet --manifest-path "$here/export/Cargo.toml"; }

draw() {
  exporter
  mkdir -p "$NOVA_VIEWS"
  : > "$NOVA_VIEWS/views.txt"
  source "$here/views.sh"
  for f in "$here"/views/*.sh; do [ ! -e "$f" ] || source "$f"; done
  ground_unity Build.Draw -force-glcore
}

what=ground # or sea: views/*.sh may have both kinds, and `draw` and `sea-draw` each take their own
view() { # name planet sun-height sun-bearing morph air, then terrain-export's arguments
  local name=$1 planet=$2 set="$3 $4 $5 $6"
  shift 6
  [ "$what" = ground ] || return 0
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
sea_view() { # [PLANET=Eve] name sun-height sun-bearing air instants, then terrain-export's arguments
  local name=$1 set="$2 $3 0 $4 1280 720 $5"
  shift 5
  [ "$what" = sea ] || return 0
  [ -z "$ONLY" ] || [[ " $ONLY " == *" $name "* ]] || return 0
  "$here/export/target/release/terrain-export" "${PLANET:-Kerbin}" "$@" -o "$NOVA_VIEWS/$name.bin"
  echo "$name ${PLANET:-Kerbin} $set" >> "$NOVA_VIEWS/sea-views.txt"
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
cave_bundles() {
  unity SmallBuild.Bundles -nographics
  for p in linux macos windows; do
    install -D "$project/Bundles/cave-$p/nova-cave" "$out/bundles/$p/nova-cave"
  done
}
air_bundles() {
  unity SmallBuild.AirBundles -nographics
  for p in linux macos windows; do
    install -D "$project/Bundles/air-$p/nova-air" "$out/bundles/$p/nova-air"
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
  cave) cave_bundles ;;
  air) air_bundles ;;
  air-test) unity AirTests.All -force-glcore ;;
  lava) lava_bundles ;;
  lava-test) lava_skin; unity LavaBuild.Test -force-glcore ;;
  lava-draw) # and the names of those to draw, else all
    shift
    ONLY="$*"
    exporter
    mkdir -p "$NOVA_VIEWS"
    : > "$NOVA_VIEWS/lava-views.txt"
    source "$here/lava-views.sh"
    lava_skin
    unity LavaBuild.Draw -force-glcore
    ;;
  sea) sea_bundles ;;
  sea-test) unity SeaBuild.Test -force-glcore ;;
  sea-draw) # and the names of those to draw, else all
    shift
    ONLY="$*"
    what=sea
    exporter
    mkdir -p "$NOVA_VIEWS"
    : > "$NOVA_VIEWS/sea-views.txt"
    source "$here/sea-views.sh"
    for f in "$here"/views/*.sh; do [ ! -e "$f" ] || source "$f"; done
    unity SeaBuild.Draw -force-glcore
    ;;
  textures) textures ;;
  bundles)
    fresh_textures
    ground_unity Build.Bundles -nographics
    rm -rf "$out/bundles"
    for p in linux macos windows; do
      install -D "$project/Bundles/$p/nova-terrain" "$out/bundles/$p/nova-terrain"
    done
    # For built.sh to say which are installed.
    if [ "$ground" != "$NOVA_TEXTURES" ]; then echo "scanned surfaces"
    else echo "generated; the scanned ones need external/nova-assets, and another build"; fi > "$out/bundles/ground.txt"
    sea_bundles
    lava_bundles
    cave_bundles
    air_bundles
    "$here/../gas-giant/build.sh" # Jool's
    ls -l "$out"/bundles/*/nova-terrain
    ;;
  test)
    fresh_textures
    ground_unity Build.Test -force-glcore
    ;;
  draw) # and the names of those to draw, else all
    shift
    ONLY="$*"
    fresh_textures
    draw
    ;;
  scans)
    if ! have_scans; then
      echo "the scans are not checked out: git submodule update --init --checkout external/nova-assets" >&2
      exit 1
    fi
    if [ "${2:-}" = extra ]; then
      ground="$out/textures-extra"
      prepare "$ground" --extra
    else
      ground="$out/textures-scans"
      prepare "$ground"
    fi
    ground_unity Build.Bundles -nographics
    for p in linux macos windows; do
      install -D "$project/Bundles/$p/nova-terrain" "$out/bundles-scans/$p/nova-terrain"
    done
    ls -l "$out"/bundles-scans/*/nova-terrain
    ;;
  *) sed -n '2,18p' "$0"; exit 2 ;;
esac
