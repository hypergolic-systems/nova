# Whether what draws Nova's own planets is built and no older than its
# sources. Sourced from the repository's root by the justfile's client-install
# and laptop: what is wrong is added to `terrain_missing`, a line each.
terrain_missing=""

built() { # file, how to build it, its sources...
    local file=$1 how=$2; shift 2
    if [ ! -f "$file" ]; then terrain_missing+="  $file is not built: $how"$'\n'
    elif [ -n "$(find "$@" -type f -newer "$file" -print -quit)" ]; then terrain_missing+="  $file is older than its sources: $how"$'\n'; fi
}

# The ground's textures are the scanned ones where they are built (build.sh
# scans), else the generated ones, which need no downloads. `terrain_ground` is
# the bundle to install, `terrain_look` which it is.
built_bundles() { # linux, macos or windows
    local out=target/terrain-shaders shaders=tools/terrain-shaders
    local dir=$out/bundles/$1
    if [ -f "$out/bundles-scans/$1/nova-terrain" ]; then
        terrain_ground=$out/bundles-scans/$1/nova-terrain terrain_look="scanned surfaces"
        built "$terrain_ground" "$shaders/build.sh scans" "$shaders/unity" "$shaders"/{make_textures.py,prepare_scans.py,scans.toml}
    else
        terrain_ground=$dir/nova-terrain terrain_look="generated textures; $shaders/build.sh scans makes the scanned ones"
        built "$terrain_ground" "$shaders/build.sh" "$shaders/unity" "$shaders/make_textures.py"
    fi
    built "$dir/nova-sea" "$shaders/build.sh sea" "$shaders"/unity/Assets/Nova/{Sea.shader,Sea.cginc,SeaWaves.shader}
    built "$dir/nova-lava" "$shaders/build.sh lava" "$shaders"/unity/Assets/Nova/Lava* "$shaders/unity/Assets/Editor/LavaCrust.shader"
}
