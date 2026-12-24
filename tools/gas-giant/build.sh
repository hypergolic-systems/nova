#!/usr/bin/env bash
# Jool's shader and painted clouds, as AssetBundles for KSP.
#
#   build.sh             the clouds if they are missing or old, then the bundles:
#                        target/gas-giant/bundles/{linux,macos,windows}/nova-jool
#   build.sh test        the shader's tests, on this machine's graphics
#   build.sh draw [names]  the views of views.txt, or those named, to tmp/gas-giant
#   build.sh preview [names]  the same without Unity or a display, by
#                        preview.py: seconds, for work on the look
#   build.sh textures    the clouds alone
#
# The clouds are computed (bake/, from jool.txt): nothing is downloaded and
# nothing of stock's is in them. Unity 2019.4 as in ../terrain-shaders;
# test and draw need an OpenGL display (default :1) and open no window.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/target/gas-giant"
project="$out/project"
export NOVA_TEXTURES="$out/textures" NOVA_VIEWS="$root/tmp/gas-giant"
unity_libs="$HOME/Unity/compat/lib"

textures() { # a file whose date is the last bake's: raw ones only if they are old
  local last="$NOVA_TEXTURES/detail.raw"
  if [ "${1:-}" != again ] && [ -f "$last" ] && [ -z "$(find "$here/bake/src" "$here/jool.txt" -type f -newer "$last" -print -quit)" ]; then return; fi
  cargo build --release --quiet --manifest-path "$here/bake/Cargo.toml" --target-dir "$out/bake"
  "$(find "$out/bake" "${CARGO_BUILD_BUILD_DIR:-$out/bake}" -path '*release/gas-giant-bake' -type f | head -1)" "$here/jool.txt" "$NOVA_TEXTURES"
}

unity() { # method, and the editor's own arguments
  local method=$1 log="$out/$1.log" rc=0
  shift
  mkdir -p "$project/Assets/Client"
  rm -f "$log"
  rsync -a --delete --exclude /Library --exclude /Bundles --exclude /Temp --exclude /Logs \
    --exclude '*.meta' --exclude '/Assets/Nova/*.asset' --exclude /Assets/Client --exclude /Assets/Nova/jool.txt --exclude /views.txt "$here/unity/" "$project/"
  cp -p "$root"/plugins/Nova.Client/Planet/GasGiant{,Look}.cs "$project/Assets/Client/"
  cp -p "$here/jool.txt" "$project/Assets/Nova/"
  cp -p "$here/views.txt" "$project/"
  LD_LIBRARY_PATH="$unity_libs" DISPLAY="${DISPLAY:-:1}" /usr/bin/unity --no-banner --non-interactive run "$project" \
    --editor-version 2019.4.18f1 --timeout 1500 --log-file "$log" --no-tail -- "$@" -executeMethod "$method" || rc=$?
  grep -E '^NOVA|error CS|[Ss]hader error' "$log" | awk '!seen[$0]++' || true
  # Unity builds a bundle around a shader that does not compile.
  if [ "$rc" != 0 ] || ! grep -q '^NOVA finished' "$log" || grep -q '[Ss]hader error' "$log"; then
    echo "failed ($rc): see $log" >&2
    exit 1
  fi
}

mkdir -p "$out" "$NOVA_VIEWS"
case "${1:-bundles}" in
  bundles)
    textures
    unity Build.Bundles -nographics
    for p in linux macos windows; do install -D "$project/Bundles/$p/nova-jool" "$out/bundles/$p/nova-jool"; done
    ls -l "$out"/bundles/*/nova-jool
    ;;
  textures) textures again ;;
  test) textures; unity Build.Test -force-glcore ;;
  draw) shift; textures; NOVA_ONLY="$*" unity Build.Draw -force-glcore ;;
  preview) shift; textures; "$here/preview.py" "$NOVA_TEXTURES" "$NOVA_VIEWS" "$@" ;;
  *) sed -n '2,16p' "$0"; exit 2 ;;
esac
