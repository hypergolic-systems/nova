# Whether what draws Nova's own planets is built and no older than its
# sources. Sourced from the repository's root by the justfile's client-install
# and laptop: what is wrong is added to `terrain_missing`, a line each.
terrain_missing=""

older() { # file, its sources...
    local file=$1; shift
    [ -n "$(find "$@" -type f -newer "$file" -print -quit)" ]
}

built() { # file, how to build it, its sources...
    local file=$1 how=$2; shift 2
    if [ ! -f "$file" ]; then terrain_missing+="  $file is not built: $how"$'\n'
    elif older "$file" "$@"; then terrain_missing+="  $file is older than its sources: $how"$'\n'; fi
}

# `terrain_ground` is the ground's bundle, `terrain_look` what build.sh made its
# textures from.
built_bundles() { # linux, macos or windows
    local dir=target/terrain-shaders/bundles/$1 shaders=tools/terrain-shaders
    terrain_ground=$dir/nova-terrain
    terrain_look=$(cat target/terrain-shaders/bundles/ground.txt 2>/dev/null || echo unknown)
    built "$terrain_ground" "$shaders/build.sh" "$shaders/unity" "$shaders"/{make_textures.py,prepare_scans.py,scans.toml} \
        plugins/Nova.Client/Planet/Looks/GroundLayer.cs $(ls -d "$shaders/layers" 2>/dev/null)
    built "$dir/nova-sea" "$shaders/build.sh sea" "$shaders"/unity/Assets/Nova/{Sea.shader,Sea.cginc,SeaWaves.shader}
    built "$dir/nova-lava" "$shaders/build.sh lava" "$shaders"/unity/Assets/Nova/Lava* "$shaders/unity/Assets/Editor/LavaCrust.shader"
    built "$dir/nova-cave" "$shaders/build.sh cave" "$shaders"/unity/Assets/Nova/CaveGlow.shader
    built "$dir/nova-air" "$shaders/build.sh air" "$shaders"/unity/Assets/Nova/{GlobeAir.shader,Air.cginc}
}

# Jool's clouds, `jool`. Only a warning, not `terrain_missing`: the ground does
# without them, and an old Jool is still Nova's.
jool_bundle() { # linux, macos or windows
    local dir=tools/gas-giant
    jool=target/gas-giant/bundles/$1/nova-jool
    if [ ! -f "$jool" ]; then echo "warning: Jool stays stock's: $jool is not built: $dir/build.sh" >&2
    elif older "$jool" "$dir/jool.txt" "$dir"/bake/{Cargo.toml,Cargo.lock,src} "$dir"/unity/Assets/Nova "$dir/unity/Assets/Editor/Build.cs"; then
        echo "warning: Jool is an old one: $jool is older than its sources: $dir/build.sh" >&2
    fi
}
