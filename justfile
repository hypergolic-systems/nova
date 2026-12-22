# Nova — top-level build orchestration

set positional-arguments

# Sibling Dragonglass checkout. Required for stub sync, UI build, and
# anything that crosses repo boundaries. Set in your shell rc:
#   export DRAGONGLASS_PATH=~/dev/dragonglass
dragonglass_path := env_var_or_default('DRAGONGLASS_PATH', '')

default:
    @just --list

# --- Cross-repo (~/dev/dragonglass via $DRAGONGLASS_PATH) ---

# Validate $DRAGONGLASS_PATH points at a real Dragonglass checkout.
# Used as a dependency by sync-dragonglass-stubs and ui-bootstrap.
_dragonglass-check:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ -z "{{dragonglass_path}}" ]; then
        echo "error: DRAGONGLASS_PATH not set" >&2
        exit 1
    fi
    if [ ! -d "{{dragonglass_path}}/ui/packages/instruments" ]; then
        echo "error: DRAGONGLASS_PATH={{dragonglass_path}} doesn't look like a Dragonglass checkout" >&2
        exit 1
    fi

# Copy fresh Dragonglass DLLs into stubs/dragonglass/. Run after
# Dragonglass-side changes to refresh Nova's build references.
sync-dragonglass-stubs: _dragonglass-check
    mkdir -p stubs/dragonglass
    cp "{{dragonglass_path}}/mod/Dragonglass.Hud/build/Dragonglass.Hud.dll" stubs/dragonglass/
    cp "{{dragonglass_path}}/mod/Dragonglass.Telemetry/build/Dragonglass.Telemetry.dll" stubs/dragonglass/
    @echo "Synced Dragonglass DLLs from {{dragonglass_path}}"

# --- Waterfall (external/waterfall submodule) ---

# Build the vendored Waterfall submodule. Nova references the resulting
# Waterfall.dll directly from external/waterfall/Source/Waterfall/bin/.
# The submodule is pinned at a specific upstream commit; to bump,
# `cd external/waterfall && git fetch && git checkout <ref>` then
# `git add external/waterfall && git commit` from the Nova root.
waterfall-build config="Release":
    #!/usr/bin/env bash
    set -euo pipefail
    if [ ! -f external/waterfall/Source/Waterfall/Waterfall.csproj ]; then
        echo "error: Waterfall submodule not initialized — run 'git submodule update --init external/waterfall'" >&2
        exit 1
    fi
    # Waterfall uses KSPBuildTools, which wants a KSP install. Point it at
    # our stubs/ instead so the build is the same on every machine and in
    # CI. Set KSP_ROOT to build against a real install.
    args=()
    if [ -z "${KSP_ROOT:-}" ]; then
        args+=("-p:KSPBT_GameRoot=$PWD/stubs" "-p:KSPBT_ManagedPath=$PWD/stubs")
    fi
    dotnet build external/waterfall/Source/Waterfall/Waterfall.csproj -c {{config}} "${args[@]}"

# --- UI (ui/) ---

# One-time setup: symlink Dragonglass into ui/external/, then npm install
# the workspace. Re-run after switching DRAGONGLASS_PATH.
ui-bootstrap: _dragonglass-check
    mkdir -p ui/external
    ln -sfn "{{dragonglass_path}}" ui/external/dragonglass
    cd ui && npm install

# Regenerate the TypeScript bindings for the topic channel from
# proto/nova_topics.proto (protobuf-es, via the `buf` binary that npm
# installs; no system protoc needed). Output is gitignored:
# ui/packages/topic-client/src/gen/.
ui-proto: ui-bootstrap
    cd ui && npm -w @nova/topic-client run proto

# Vite library-mode build → ui/apps/nova/dist/hud.js (deployed to
# GameData/Nova/UI/ by `just dist`). Typechecks first so build never
# ships a bundle that wouldn't pass CI.
ui-build: ui-typecheck
    cd ui && npm run build

# Vite dev server for developing the UI in a plain browser. It also runs
# the mock topic server (ui/packages/topic-client/mock) on the same port,
# so server-backed views have live data with no game and no nova-server.
#   http://localhost:5173/                  flight scene against the mock
#   http://localhost:5173/?nova=off         old data path only
#   http://localhost:5173/?nova=ws://...    a real nova-server
ui-dev *args: ui-proto
    cd ui && npm run dev -- "$@"

# The browser UI against the real server instead of the mock: starts
# `nova-server --dev`, flies the scripted demonstration flight against it on
# a loop (standing in for KSP), and runs the Vite dev server. Open
#   http://localhost:5173/?nova=ws://127.0.0.1:47601/topics
# Ctrl-C stops all three.
ui-dev-server *args: ui-proto server-build
    #!/usr/bin/env bash
    set -euo pipefail
    data=$(mktemp -d)
    trap 'kill $(jobs -p) 2>/dev/null; rm -rf "$data"' EXIT
    target/debug/nova-server --dev --data-dir "$data" --log-stderr > /dev/null &
    sleep 0.5
    target/debug/nova-scripted-client --control 127.0.0.1:47600 --commands 127.0.0.1:47602 &
    echo "Pause and warp: echo \"pause\" | nc 127.0.0.1 47602   (pause | resume | warp <n>)"
    echo "UI: http://localhost:5173/?nova=ws://127.0.0.1:47601/topics"
    cd ui && npm run dev -- "$@"

# The editor's staging stack against the real server: starts
# `nova-server --dev`, has the scripted client enter the editor and build a
# craft there (empty | probe | satellite | two-stage | boosters |
# undefined-part | large), and runs the Vite dev server. Open
#   http://localhost:5173/?scene=editor&nova=ws://127.0.0.1:47601/topics
# Ctrl-C stops all three.
ui-dev-editor craft="boosters" *args: ui-proto server-build
    #!/usr/bin/env bash
    set -euo pipefail
    data=$(mktemp -d)
    trap 'kill $(jobs -p) 2>/dev/null; rm -rf "$data"' EXIT
    target/debug/nova-server --dev --data-dir "$data" --log-stderr > /dev/null &
    sleep 0.5
    target/debug/nova-scripted-client --control 127.0.0.1:47600 --editor "{{craft}}" --editor-hold &
    echo "UI: http://localhost:5173/?scene=editor&nova=ws://127.0.0.1:47601/topics"
    cd ui && npm run dev -- "$@"

# Project-graph TS check (root `npm run typecheck` is `tsc -b`) plus the
# per-workspace check of Nova's own workspaces — svelte-check catches
# Svelte template errors that `tsc -b` skips. Dragonglass sources that
# Nova imports are checked as part of Nova's program; Dragonglass's own
# per-package typecheck is left to the Dragonglass repo (it needs an
# `npm install` inside that checkout).
ui-typecheck: ui-proto
    cd ui && npm run typecheck && npm run typecheck -w @nova/app -w @nova/topic-client

# UI tests (vitest). The app's: invariants of its pure logic (src/design:
# fleet list, card placement, the warp-stop rule; src/staging: rows, drops),
# and the staging stack mounted in a DOM against the in-memory mock. The
# topic-channel client's: unit tests and the client against the TypeScript
# mock. And — when target/debug holds the nova-server binaries — the client
# and the staging stack against the real server. `just ui-test-server`
# builds them.
ui-test: ui-proto
    cd ui && npm -w @nova/topic-client run test
    cd ui && npm -w @nova/app run test

# The TypeScript client against a real nova-server process flown by the
# scripted client, and the staging stack against one whose editor the
# scripted client has built a craft in. Fails, rather than skips, if the
# binaries are missing.
ui-test-server: ui-proto server-build
    cd ui && NOVA_REQUIRE_SERVER=1 npm -w @nova/topic-client run test -- test/server-e2e.test.ts test/server-launch.test.ts
    cd ui && NOVA_REQUIRE_SERVER=1 npm -w @nova/app run test -- src/staging/server-e2e.test.ts src/components/editor/editor-tanks-e2e.test.ts src/craft/server-e2e.test.ts src/components/power/power-server-e2e.test.ts

# --- Proto (proto/ → legacy/Nova.Core/Persistence/Protos/Generated/) ---

# Regenerate C# proto bindings via protobuf-net's protogen.
# Output is gitignored — every fresh checkout must run this before build.
proto:
    mkdir -p legacy/Nova.Core/Persistence/Protos/Generated
    rm -f legacy/Nova.Core/Persistence/Protos/Generated/*.cs
    dotnet tool restore
    dotnet protogen --csharp_out=legacy/Nova.Core/Persistence/Protos/Generated --proto_path=proto '+oneof=enum' nova.proto

# --- Legacy: the old mod (legacy/), kept as the porting reference ---

legacy-build config="Release": proto (waterfall-build config)
    dotnet build legacy/Nova/Nova.csproj -c {{config}}

legacy-clean:
    dotnet clean legacy/Nova/Nova.csproj
    rm -rf legacy/Nova.Core/build legacy/Nova/build

# Run the Rust test suites (server/, tools/).
test: rust-test

# --- Rust (server/, tools/) ---

# Build the save-cli binary in release mode.
save-cli-build:
    cargo build --release -p nova-save-cli

# Run save-cli (forward args, e.g. `just save-cli dump some.nvs`).
save-cli *args: save-cli-build
    target/release/nova-save-cli "$@"

# The census of stock parts (tools/stock-census/README.md): what every stock
# part is made of, what Nova must do about each stock module, which parts
# have a Nova design (data/Parts) and how much of it is simulated, and the
# delta-v of stock stacks against Nova's. Draft definitions for other parts
# are written to target/ as an analysis aid only: nothing generated goes
# into data/.
# Writes target/stock-census/ and refreshes the tables in the document.
# Needs a KSP install: $KSP_GAMEDATA, or ./game/GameData.
# `just stock-census --with keep,defs,srb` instead answers "how many parts
# work if these are built".
stock-census *args:
    cargo run --release -q -p stock-census -- --doc tools/stock-census/README.md "$@"

# --- nova-server (server/nova-server, tools/scripted-client) ---

# Build the server and the scripted client that stands in for KSP.
server-build:
    cargo build -p nova-server -p nova-scripted-client -p nova-dbg

# Run the server standalone (forward args). With no KSP it holds an empty
# world; `just server-demo` in another terminal gives it something to do.
#   just server-dev                 control 127.0.0.1:47600, topics ws://127.0.0.1:47601/topics
server-dev *args: server-build
    target/debug/nova-server --dev --log-stderr "$@"

# The same on stock's parts, with no KSP: the definitions Nova ships
# (data/), stock-shaped PART configs for the titles, and the attach nodes
# extracted from a real KSP (`just extract-attach-nodes`). This is the
# catalogue that has the `slice` craft. The stock-shaped fixture has the
# slice's seven parts only, so the server warns once for every other
# definition in data/ and does not use it.
server-dev-stock *args: server-build
    target/debug/nova-server --dev --log-stderr \
        --gamedata server/nova-server/fixtures/stock-shaped/GameData \
        --definitions data --definitions server/nova-server/fixtures/extracted "$@"

# Fly the scripted demonstration flight against a running `just server-dev`,
# on a loop (forward args, e.g. `--speed 10 --passes 1`).
server-demo *args: server-build
    target/debug/nova-scripted-client "$@"

# The server's tests: unit tests, the core driven in-process, and the
# end-to-end scripted flights against a real server process.
server-test:
    cargo build -p nova-server
    cargo test -p nova-proto -p nova-server -p nova-scripted-client -p nova-dbg

# The debug channel's CLI (tools/nova-dbg): `just dbg --data-dir nova-data/laptop status`.
# Finds the server through <data dir>/server.json (or NOVA_DATA_DIR).
dbg *args:
    cargo run -q -p nova-dbg -- "$@"

# Replay a black-box journal (<data dir>/journal/*.nvj): `just replay <journal>
# [--out DIR] [--until P] [--save-at P]`, P a tick or ut=<s>. A replay must
# run on the binary that recorded the journal (it refuses any other), so this
# runs the one already built (release if there is one, else debug) and never
# `cargo run`, which would rebuild it.
replay *args:
    #!/usr/bin/env bash
    set -euo pipefail
    bin=target/release/nova-server
    [ -x "$bin" ] || bin=target/debug/nova-server
    exec "$bin" replay "$@"

# Run every Rust crate's tests. Building HiGHS needs cmake and libclang.
rust-test:
    cargo test --workspace

# Run save-cli's Rust tests (smoke tests for the dump pipeline).
save-cli-test:
    cargo test --release -p nova-save-cli

# Install nova-save-cli to ~/.cargo/bin/ for use anywhere on PATH.
save-cli-install:
    cargo install --path tools/save-cli

# --- KSP-in-the-loop harness (plugins/Nova.TestDriver + tools/ksp-harness) ---
#
# Nova.TestDriver is a stock-only KSPAddon that executes line-delimited JSON
# commands from 127.0.0.1 on KSP's main thread. ksp-harness launches KSP
# headless (-batchmode -nographics), drives it, and runs scripted scenarios.
# Neither depends on Nova, Waterfall, Dragonglass or ModuleManager.

# The KSP install the harness boots (and the base for fast-profile clones).
# One KSP runs per install; other installs' processes are never touched.
# The `game` link exists in the main checkout only: from a worktree
# (.worktrees/<name>) the main checkout's is used.
harness_ksp_dir := env_var_or_default('KSP_HARNESS_KSP_DIR', if path_exists(justfile_directory() / 'game' / 'KSP.x86_64') == "true" { justfile_directory() / 'game' } else { parent_directory(`git rev-parse --path-format=absolute --git-common-dir`) / 'game' })
# The fast-boot test install: a symlink clone of harness_ksp_dir (~40 MB).
harness_fast_dir := env_var_or_default('KSP_HARNESS_FAST_DIR', justfile_directory() / 'target/ksp-fast')

# Build the in-game test driver.
test-driver-build config="Release":
    dotnet build plugins/Nova.TestDriver/Nova.TestDriver.csproj -c {{config}}

# Install the test driver into a KSP directory (default ./game). It is
# inert unless KSP is started with NOVA_TESTDRIVER_PORT set.
test-driver-install ksp_path=harness_ksp_dir: test-driver-build
    mkdir -p "{{ksp_path}}/GameData/NovaTestDriver"
    cp plugins/Nova.TestDriver/build/Nova.TestDriver.dll "{{ksp_path}}/GameData/NovaTestDriver/"
    @echo "Installed → {{ksp_path}}/GameData/NovaTestDriver"

# Build the harness client.
harness-build:
    cargo build --release -p ksp-harness

# Run the harness CLI against ./game (forward args):
#   just harness start | status | stop
#   just harness cmd launch craft="Kerbal X"
#   just harness wait scene==FLIGHT flight_ready==true
harness *args: harness-build
    KSP_HARNESS_KSP_DIR="{{harness_ksp_dir}}" target/release/ksp-harness "$@"

# Boot KSP headless, run one scenario, quit KSP. Exit code 0 = pass.
harness-run scenario="smoke": test-driver-install harness-build
    target/release/ksp-harness --ksp-dir "{{harness_ksp_dir}}" run {{scenario}}

# The milestone-1 check: stock craft to the pad, warp, launch.
harness-smoke: (harness-run "smoke")

# Build the fast-boot test install: a clone of the base install without the
# expansions and KSPedia, and with only the parts the given stock craft
# (comma-separated names or .craft paths) use. Boots in about a quarter of
# the time. Stock content only: re-think the part list once Nova's own parts
# are installed.
harness-fast-install crafts="Jumping Flea": test-driver-install harness-build
    target/release/ksp-harness --ksp-dir "{{harness_ksp_dir}}" clone "{{harness_fast_dir}}" --force \
        --no-expansions --no-kspedia --keep-craft "{{crafts}}"

# harness-run on the fast-boot install, with texture loading stubbed out.
# Not for anything that looks at pixels, expansion content or other parts.
harness-run-fast scenario="smoke" crafts="Jumping Flea": (harness-fast-install crafts)
    target/release/ksp-harness --ksp-dir "{{harness_fast_dir}}" --run-dir target/ksp-harness-fast \
        --fast-boot stub-textures run {{scenario}}

harness-smoke-fast: (harness-run-fast "smoke")

# --- Parts (parts/: build123d -> KSP .mu + .cfg + textures) ---

# Build KSP part assets (.mu, textures, PART .cfg) from build123d scripts
# into parts/build/<name>/. Pass part names to build a subset.
parts-build *args:
    uv run --project parts nova-parts build "$@"

# List all build123d part definitions registered under parts/defs/.
parts-list:
    uv run --project parts nova-parts list

# Inspect a KSP .mu model file (generated or stock).
parts-inspect file:
    uv run --project parts nova-parts inspect "{{file}}"

# Render a fast 2x2 shaded preview sheet PNG (default: tmp/<part>-preview.png, no KSP needed).
parts-render part out="":
    #!/usr/bin/env bash
    set -euo pipefail
    dest="{{out}}"
    [ -n "$dest" ] || dest="tmp/{{part}}-preview.png"
    uv run --project parts nova-parts render "{{part}}" -o "$dest"

# Export a part to glTF 2.0 (.glb) for painting in Blender / Substance (pass --unwrap for xatlas UVs).
parts-export-glb part out="" *args:
    #!/usr/bin/env bash
    set -euo pipefail
    part="$1"
    dest="${2:-}"
    [ -n "$dest" ] || dest="tmp/${part}.glb"
    shift $(( $# >= 2 ? 2 : $# ))
    uv run --project parts nova-parts export-glb "$part" -o "$dest" "$@"

# Run the Python unit and invariant tests for the build123d -> KSP pipeline.
parts-test *args:
    uv run --project parts pytest "$@"

# --- Nova.Client: the KSP mod as a client of nova-server (plugins/Nova.Client) ---
#
# Replaces legacy/Nova (the old design); never install the two together.

# Regenerate the client's C# bindings for the persistence and control
# schemas (output is gitignored).
client-proto:
    mkdir -p plugins/Nova.Client/Generated
    rm -f plugins/Nova.Client/Generated/*.cs
    dotnet tool restore
    dotnet protogen --csharp_out=plugins/Nova.Client/Generated --proto_path=proto '+oneof=enum' nova.proto nova_control.proto nova_realtime.proto
    # protogen (3.2 and 3.4 alike) gives each proto3 `optional` field, a
    # oneof of its own, a Case property over a field it never declares
    # (`__pbn___<name>`): those properties and their enums go. Presence is
    # read with ShouldSerialize<Name>().
    sed -i.orig -E '/OneofCase\)__pbn___[A-Za-z0-9_]+\.Discriminator;/,/^        }$/d' plugins/Nova.Client/Generated/*.cs
    rm -f plugins/Nova.Client/Generated/*.orig

client-build config="Release": client-proto
    dotnet build plugins/Nova.Client/Nova.Client.csproj -c {{config}}

# Check the client's real-time channel and playout (plugins/Nova.Client/Viewer)
# against a snapshot stream recorded from a real nova-server through a lossy
# network, and against made-up streams for cuts and bad datagrams
# (plugins/Nova.ViewerCases, net8.0). The stream is checked in, since writing
# one needs a running server in wall time; `just viewer-stream` records a new
# one (after a change to proto/nova_realtime.proto or the server's motion).
viewer-cases stream="plugins/Nova.ViewerCases/stream.bin": client-proto
    dotnet run -c Release --project plugins/Nova.ViewerCases -- {{stream}}

# Record the stream viewer-cases replays: the 200 ms run of
# tools/scripted-client/tests/prediction.rs writes tmp/viewer-cases/stream.bin.
viewer-stream:
    cargo build -p nova-server
    cargo test -p nova-scripted-client --test prediction
    cp tmp/viewer-cases/stream.bin plugins/Nova.ViewerCases/stream.bin

# Build the KSP plugins that run without Dragonglass: Nova.Client, its
# Waterfall bridge and the test driver.
plugins-build config="Release": (client-build config) (client-waterfall-build config) (test-driver-build config)

# Nova.Client's Waterfall bridge (plugins/Nova.Client.Waterfall): Waterfall's
# engine, RCS, gimbal and air controllers fed from the server on the parts
# Nova draws. Waterfall is required (specs/architecture.md §5.12).
client-waterfall-build config="Release": (client-build config) waterfall-build
    dotnet build plugins/Nova.Client.Waterfall/Nova.Client.Waterfall.csproj -c {{config}}

# Nova's topics on Dragonglass's in-game telemetry and the parts browser's
# pictures (plugins/Nova.Client.Dragonglass): needs $DRAGONGLASS_PATH with a
# built Dragonglass.Telemetry.dll and Dragonglass.Hud.dll. Installed by client-install only where
# Dragonglass is. Not exercised headless: Dragonglass does not run there.
client-dragonglass-build config="Release": _dragonglass-check client-build
    dotnet build plugins/Nova.Client.Dragonglass/Nova.Client.Dragonglass.csproj -c {{config}}

# Install Nova.Client and a release nova-server into a KSP directory as
# GameData/Nova (the mod, Harmony, protobuf-net, Mono's C# evaluator,
# bin/nova-server, Parts/: Nova's own parts (static PART configs from parts/
# plus built build123d parts from parts/build/), and Data/: Nova's definition
# files, from data/); where Dragonglass is, Nova.Client.Dragonglass.dll and the
# UI too.
client-install ksp_path: client-build client-waterfall-build parts-build
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build --release -p nova-server -p nova-terrain-ffi
    ksp="{{ksp_path}}"
    [ -d "$ksp/GameData" ] || { echo "error: no GameData in $ksp" >&2; exit 1; }
    if [ -e "$ksp/GameData/Nova/Nova.dll" ]; then
        echo "error: the old Nova mod is installed in $ksp; remove GameData/Nova first" >&2; exit 1
    fi
    # Where Dragonglass is installed, the bridge that publishes Nova's
    # in-game topics on it (NovaVesselPointer, NovaServer) and routes KSP's
    # scenes to Nova's UI, and the UI bundle itself: Dragonglass's import
    # map names GameData/Nova/UI/<entry>.js @nova/<entry>. Nova.Client runs
    # without. Built before the old install is removed, so a failed build
    # leaves it whole.
    dragonglass=false
    if [ -d "$ksp/GameData/Dragonglass_Telemetry" ] && [ -n "{{dragonglass_path}}" ]; then
        dragonglass=true
        just client-dragonglass-build
        just ui-build
    fi
    rm -rf "$ksp/GameData/Nova"
    mkdir -p "$ksp/GameData/Nova/bin" "$ksp/GameData/Nova/Parts"
    cp plugins/Nova.Client/build/Nova.Client.dll plugins/Nova.Client/build/0Harmony.dll "$ksp/GameData/Nova/"
    cp plugins/Nova.Client.Waterfall/build/Nova.Client.Waterfall.dll "$ksp/GameData/Nova/"
    # Waterfall is required. A player's install has it from CKAN with an
    # effects pack (WaterfallRestock); an install without it (the harness's
    # stock clones) is given the submodule's build, with no effects pack.
    if [ ! -d "$ksp/GameData/Waterfall" ]; then
        cp -R external/waterfall/GameData/Waterfall "$ksp/GameData/Waterfall"
        cp external/waterfall/Source/Waterfall/bin/Release/net4.8/Waterfall.dll "$ksp/GameData/Waterfall/Plugins/"
        echo "Waterfall was not installed: added the submodule's build (GameData/Waterfall), with no effects pack"
    fi
    # KSP loads a folder's assemblies in name order and logs an error for one
    # whose reference is not loaded yet; the library has to sort first.
    cp plugins/Nova.Client/build/protobuf-net.dll "$ksp/GameData/Nova/0protobuf-net.dll"
    # Nova's terrain, by the name Mono looks for (Planet/Native.cs), and its
    # shader and textures (Planet/GroundMaterial.cs), which only Unity can
    # build: tools/terrain-shaders/build.sh. Without them Nova runs with KSP's
    # planets and refuses to with its own (NOVA_TERRAIN=nova).
    case "$(uname -s)" in
        Darwin) library=dylib platform=macos ;;
        *) library=so platform=linux ;;
    esac
    cp "target/release/libnova_terrain_ffi.$library" "$ksp/GameData/Nova/libNovaTerrain.$library"
    bundle="target/terrain-shaders/bundles/$platform/nova-terrain"
    if [ -f "$bundle" ] && [ -f "$(dirname "$bundle")/nova-sea" ] && [ -f "$(dirname "$bundle")/nova-lava" ]; then
        cp "$bundle" "$(dirname "$bundle")/nova-sea" "$(dirname "$bundle")/nova-lava" "$ksp/GameData/Nova/"
    else
        echo "warning: no $bundle, or no nova-sea and nova-lava beside it (tools/terrain-shaders/build.sh makes it): Nova's own planets cannot be drawn in this install"
    fi
    # Mono's C# evaluator, for development commands only (DevEval.cs).
    cp plugins/Nova.Client/build/Mono.CSharp.dll "$ksp/GameData/Nova/0Mono.CSharp.dll"
    cp target/release/nova-server "$ksp/GameData/Nova/bin/"
    cp -R data "$ksp/GameData/Nova/Data"
    # Static hand-written PART configs in parts/<dir>/ (e.g. NovaPayload),
    # skipping the Python build123d workspace directories.
    for d in parts/*/; do
        base="$(basename "$d")"
        case "$base" in
            build|defs|nova_parts|tests|.*) continue ;;
        esac
        cp -R "$d" "$ksp/GameData/Nova/Parts/$base"
    done
    # Built build123d parts from parts/build/ (excluding dotfiles like .manifest.json).
    if [ -d parts/build ]; then
        (cd parts/build && find . -type f ! -name '.*') | while read -r f; do
            dest="$ksp/GameData/Nova/Parts/${f#./}"
            mkdir -p "$(dirname "$dest")"
            cp "parts/build/$f" "$dest"
        done
    fi
    if $dragonglass; then
        cp plugins/Nova.Client.Dragonglass/build/Nova.Client.Dragonglass.dll "$ksp/GameData/Nova/"
        mkdir -p "$ksp/GameData/Nova/UI"
        cp -R ui/apps/nova/dist/. "$ksp/GameData/Nova/UI/"
        echo "Dragonglass is installed: added Nova.Client.Dragonglass.dll and the UI (GameData/Nova/UI)"
    fi
    echo "Installed → $ksp/GameData/Nova"

# Nova's terrain library for KSP on a Mac (an Intel program, under Rosetta on
# Apple silicon), built on this box. It needs no signature: only arm64 code does.
terrain-mac-build:
    MACOSX_DEPLOYMENT_TARGET=11.0 uvx --from cargo-zigbuild --with ziglang cargo-zigbuild build --release -p nova-terrain-ffi --target x86_64-apple-darwin

# Nova for KSP on the laptop, against `just laptop-server` on this box over
# Tailscale. The laptop's GameData is synced both ways by Mutagen, so this
# copies file by file (each written aside, then renamed into place) and
# leaves the rest of GameData/Nova alone (PluginData/ included). Parts/
# (Nova's own parts' PART configs) from parts/. No bin/nova-server and no
# Data/: the server is this box's and reads data/.
# attach.txt names this box's tailnet address and the token in
# nova-data/laptop/token (made once, then reused).
#
# Build Nova.Client, its Dragonglass bridge, parts and the UI into the laptop's GameData/Nova, attaching to this box
laptop gamedata="game-laptop/GameData": client-build client-waterfall-build client-dragonglass-build ui-build parts-build
    #!/usr/bin/env bash
    set -euo pipefail
    gd="{{gamedata}}"
    [ -d "$gd" ] || { echo "error: $gd does not exist: the laptop's GameData is not synced yet" >&2; exit 1; }
    if [ -e "$gd/Nova/Nova.dll" ]; then
        echo "error: the old Nova mod is installed in $gd; remove $gd/Nova first" >&2; exit 1
    fi
    ip="$(tailscale ip -4 2>/dev/null | head -n1)"
    [ -n "$ip" ] || { echo "error: no tailnet address (is tailscale up?)" >&2; exit 1; }
    mkdir -p nova-data/laptop
    [ -s nova-data/laptop/token ] || od -An -tx1 -N16 /dev/urandom | tr -d ' \n' > nova-data/laptop/token
    token="$(cat nova-data/laptop/token)"
    nova="$gd/Nova"
    mkdir -p "$nova/UI" "$nova/Parts"
    # Copy $1 to $2 unless it is the same already: written beside it, then
    # renamed, so the sync never carries a half-written file.
    put() {
        cmp -s "$1" "$2" && return 0
        mkdir -p "$(dirname "$2")"
        cp "$1" "$2.laptop-tmp"
        mv -f "$2.laptop-tmp" "$2"
        echo "  $2"
    }
    put plugins/Nova.Client/build/Nova.Client.dll "$nova/Nova.Client.dll"
    put plugins/Nova.Client/build/0Harmony.dll "$nova/0Harmony.dll"
    put plugins/Nova.Client/build/protobuf-net.dll "$nova/0protobuf-net.dll"
    put plugins/Nova.Client/build/Mono.CSharp.dll "$nova/0Mono.CSharp.dll"
    put plugins/Nova.Client.Dragonglass/build/Nova.Client.Dragonglass.dll "$nova/Nova.Client.Dragonglass.dll"
    put plugins/Nova.Client.Waterfall/build/Nova.Client.Waterfall.dll "$nova/Nova.Client.Waterfall.dll"
    # Nova's own planets, for a KSP started with NOVA_TERRAIN=nova: the
    # library and the two bundles belong to this mod and to each other, so
    # where any is not built, or is older than its sources, none is installed
    # and earlier ones go.
    library=target/x86_64-apple-darwin/release/libnova_terrain_ffi.dylib
    bundle=target/terrain-shaders/bundles/macos/nova-terrain
    sea=target/terrain-shaders/bundles/macos/nova-sea
    lava=target/terrain-shaders/bundles/macos/nova-lava
    terrain_missing=""
    built() { # file, how to build it, its sources...
        local file=$1 how=$2; shift 2
        if [ ! -f "$file" ]; then terrain_missing+="  $file is not built: $how"$'\n'
        elif [ -n "$(find "$@" -type f -newer "$file" -print -quit)" ]; then terrain_missing+="  $file is older than its sources: $how"$'\n'; fi
    }
    built "$library" "just terrain-mac-build" server/nova-terrain/src server/nova-terrain-ffi/src
    built "$bundle" "tools/terrain-shaders/build.sh" tools/terrain-shaders/unity tools/terrain-shaders/make_textures.py
    built "$sea" "tools/terrain-shaders/build.sh sea" tools/terrain-shaders/unity/Assets/Nova/{Sea.shader,Sea.cginc,SeaWaves.shader}
    built "$lava" "tools/terrain-shaders/build.sh lava" tools/terrain-shaders/unity/Assets/Nova/Lava* tools/terrain-shaders/unity/Assets/Editor/LavaCrust.shader
    if [ -z "$terrain_missing" ]; then
        put "$library" "$nova/libNovaTerrain.dylib"
        put "$bundle" "$nova/nova-terrain"
        put "$sea" "$nova/nova-sea"
        put "$lava" "$nova/nova-lava"
    else
        for f in libNovaTerrain.dylib nova-terrain nova-sea nova-lava; do
            [ ! -e "$nova/$f" ] || { rm -f "$nova/$f"; echo "  removed $nova/$f (an earlier build's)"; }
        done
    fi
    [ -d "$gd/Waterfall" ] || echo "warning: Waterfall is not installed on the laptop: Nova will refuse to start. Install WaterfallRestock with CKAN (it brings Waterfall)." >&2
    (cd ui/apps/nova/dist && find . -type f) | while read -r f; do
        put "ui/apps/nova/dist/$f" "$nova/UI/${f#./}"
    done
    # Files of an earlier bundle (chunk names carry a hash).
    (cd "$nova/UI" && find . -type f) | while read -r f; do
        [ -e "ui/apps/nova/dist/$f" ] || { rm -f "$nova/UI/${f#./}"; echo "  removed $nova/UI/${f#./}"; }
    done
    # Static hand-written PART configs in parts/<dir>/ plus built build123d parts in parts/build/.
    for d in parts/*/; do
        base="$(basename "$d")"
        case "$base" in
            build|defs|nova_parts|tests|.*) continue ;;
        esac
        (cd "parts/$base" && find . -type f ! -name '.*') | while read -r f; do
            put "parts/$base/${f#./}" "$nova/Parts/$base/${f#./}"
        done
    done
    if [ -d parts/build ]; then
        (cd parts/build && find . -type f ! -name '.*') | while read -r f; do
            put "parts/build/$f" "$nova/Parts/${f#./}"
        done
    fi
    (cd "$nova/Parts" && find . -type f) | while read -r f; do
        rel="${f#./}"
        [ -e "parts/build/$rel" ] || [ -e "parts/$rel" ] || { rm -f "$nova/Parts/$rel"; echo "  removed $nova/Parts/$rel"; }
    done
    printf 'control=%s:47600\ntoken=%s\n' "$ip" "$token" > "$nova/attach.txt.laptop-tmp"
    if cmp -s "$nova/attach.txt.laptop-tmp" "$nova/attach.txt"; then
        rm -f "$nova/attach.txt.laptop-tmp"
    else
        mv -f "$nova/attach.txt.laptop-tmp" "$nova/attach.txt"
        echo "  $nova/attach.txt"
    fi
    echo "Nova for the laptop → $nova (attaches to $ip:47600; run just laptop-server)"
    if [ -n "$terrain_missing" ]; then
        printf '\nWARNING: NOVA'"'"'S OWN PLANETS ARE NOT INSTALLED. A KSP started with NOVA_TERRAIN=nova will refuse to run.\n%s' "$terrain_missing" >&2
    fi

# nova-server for the laptop's KSP (tools/laptop-server.sh), in the
# foreground: this box's tailnet address, control 47600, topics 47601, the
# laptop's token, development commands, the rules relaxed for test flights (--debug),
# saves and log in nova-data/laptop.
# Rebuilds and restarts on changes to server/, proto/ or data/ (a failed
# build keeps the running server), and starts a fresh server after each KSP
# session (KSP's Goodbye ends one).
#
# Run nova-server for the laptop on this box's tailnet address, rebuilt and restarted on change
laptop-server gamedata="game-laptop/GameData":
    tools/laptop-server.sh "$1"

# The stock parts of the slice and attitude-stock crafts: what a pruned
# test install keeps, and so the only parts it is given definitions for.
# Nova defines many more (data/Parts); a definition for a part KSP did not
# load is a warning, and the scenarios check that there are none.
nova_parts := "probeCoreOcto.v2,batteryBankMini,fuelTankSmallFlat,fuelTank,liquidEngine3.v2,liquidEngine2.v2,Decoupler.1,RCSblock.01.small,radialRCSTank"
# The test install for the client: a clone of the base install with those
# parts only, plus Nova.Client. The base install is not touched.
harness_nova_dir := env_var_or_default('KSP_HARNESS_NOVA_DIR', justfile_directory() / 'target/ksp-nova')

# structuralPanel1 is kept for its model only: Nova's own parts load it as
# their stand-in (parts/), and it has no definition.
harness-nova-install: test-driver-install harness-build
    #!/usr/bin/env bash
    set -euo pipefail
    target/release/ksp-harness --ksp-dir "{{harness_ksp_dir}}" clone "{{harness_nova_dir}}" --force \
        --no-expansions --no-kspedia --keep-parts "{{nova_parts}},structuralPanel1"
    just client-install "{{harness_nova_dir}}"
    # Definitions for the kept parts and Nova's own only, the resources and
    # the groups.
    parts="{{harness_nova_dir}}/GameData/Nova/Data/Parts"
    rm -rf "$parts"
    mkdir -p "$parts/Stock" "$parts/Nova"
    cp data/Parts/groups.toml "$parts/"
    cp data/Parts/Nova/*.toml "$parts/Nova/"
    IFS=, read -ra kept <<< "{{nova_parts}}"
    for part in "${kept[@]}"; do
        cp "data/Parts/Stock/$part.toml" "$parts/Stock/"
    done

# KSP-in-the-loop scenarios for Nova.Client (tools/ksp-harness/src/nova.rs):
#   just harness-nova                     the whole slice, one KSP
#   just harness-nova nova-connect        one scenario
harness-nova scenarios="nova-connect nova-scenes nova-launch nova-pad nova-burn nova-stage nova-break nova-crash nova-saves nova-placement nova-debug nova-attitude nova-sound": harness-nova-install
    target/release/ksp-harness --ksp-dir "{{harness_nova_dir}}" --run-dir target/ksp-harness-nova \
        --fast-boot stub-textures --ksp-env NOVA_DEV_COMMANDS=1 run {{scenarios}}

# Aerodynamics in KSP (tools/ksp-harness/src/nova_aero.rs), on a clone of
# its own: the parts of harness-nova and stock's Mk16 parachute, which Nova
# has no design for and the harness gives a stand-in definition
# (tools/ksp-harness/fixtures/aero). nova-launch compares the checked-in
# attach nodes with every simulated part KSP reports, so it is not run here.
#   just harness-nova-aero                 both scenarios, one KSP (~8 min)
#   just harness-nova-aero nova-aero-drag  one
harness_nova_aero_dir := env_var_or_default('KSP_HARNESS_NOVA_AERO_DIR', justfile_directory() / 'target/ksp-nova-aero')

harness-nova-aero-install: test-driver-install harness-build
    #!/usr/bin/env bash
    set -euo pipefail
    target/release/ksp-harness --ksp-dir "{{harness_ksp_dir}}" clone "{{harness_nova_aero_dir}}" --force \
        --no-expansions --no-kspedia --keep-parts "{{nova_parts}},parachuteSingle,structuralPanel1"
    just client-install "{{harness_nova_aero_dir}}"
    parts="{{harness_nova_aero_dir}}/GameData/Nova/Data/Parts"
    rm -rf "$parts"
    mkdir -p "$parts/Stock" "$parts/Nova" "$parts/Harness"
    cp data/Parts/groups.toml "$parts/"
    cp data/Parts/Nova/*.toml "$parts/Nova/"
    IFS=, read -ra kept <<< "{{nova_parts}}"
    for part in "${kept[@]}"; do
        cp "data/Parts/Stock/$part.toml" "$parts/Stock/"
    done
    cp tools/ksp-harness/fixtures/aero/*.toml "$parts/Harness/"

harness-nova-aero scenarios="nova-aero-drag nova-aero-chute": harness-nova-aero-install
    target/release/ksp-harness --ksp-dir "{{harness_nova_aero_dir}}" --run-dir target/ksp-harness-nova-aero \
        --fast-boot stub-textures --ksp-env NOVA_DEV_COMMANDS=1 run {{scenarios}}

# The scenarios for the world beyond one flight (tools/ksp-harness/src/nova_fleet.rs):
# ghosts, the tracking station, time warp on rails, sphere-of-influence
# changes, physics range, saves with several vessels, the active-vessel
# rule. Their vessels are put straight into orbit by the server's
# development placement command, which NOVA_DEV_COMMANDS=1 switches on.
#   just harness-nova-fleet               all of them, one KSP (~6 min)
#   just harness-nova-fleet nova-warp     one scenario
harness-nova-fleet scenarios="nova-ephemeris nova-tracking nova-warp nova-soi nova-rendezvous nova-fleet-saves nova-wreck": harness-nova-install
    target/release/ksp-harness --ksp-dir "{{harness_nova_dir}}" --run-dir target/ksp-harness-nova \
        --fast-boot stub-textures --ksp-env NOVA_DEV_COMMANDS=1 run {{scenarios}}

# The whole of stock with every definition Nova ships: a clone of the base
# install with nothing left out (expansions included, real textures), plus
# Nova.Client and all of data/. Every stock part with a definition is taken
# over; ReStock Plus's definitions are warnings, the base install not
# having it. One KSP, ~2.5 min, most of it the boot.
harness_nova_full_dir := env_var_or_default('KSP_HARNESS_NOVA_FULL_DIR', justfile_directory() / 'target/ksp-nova-full')

harness-nova-full scenarios="nova-full-install nova-scenes": test-driver-install harness-build
    target/release/ksp-harness --ksp-dir "{{harness_ksp_dir}}" clone "{{harness_nova_full_dir}}" --force
    just client-install "{{harness_nova_full_dir}}"
    target/release/ksp-harness --ksp-dir "{{harness_nova_full_dir}}" --run-dir target/ksp-harness-nova-full \
        --ksp-env NOVA_DEV_COMMANDS=1 run {{scenarios}}

# The editor (tools/ksp-harness/src/nova_editor.rs), on the same full
# install: a craft is built in stock's editor from stock parts, with a
# symmetric pair, staged by the server, launched from the document and
# flown; then a wider sample of the defined parts is put into vessels;
# Nova's parts browser picks and throws away parts in stock's editor
# (nova-editor-browser); files, history, loadouts, power and previews;
# a launcher and its payload launched from the pad (nova-editor-payload).
#   just harness-nova-editor               every scenario, one KSP (~15 min)
#   just harness-nova-editor nova-editor   one scenario
harness-nova-editor-install: test-driver-install harness-build
    target/release/ksp-harness --ksp-dir "{{harness_ksp_dir}}" clone "{{harness_nova_full_dir}}" --force
    just client-install "{{harness_nova_full_dir}}"

# NOVA_UI=1: the client behaves as if Nova's UI (Nova.Client.Dragonglass)
# were installed, hiding stock's editor toolbar, parts list and flight staging stack,
# which the clone (no Dragonglass) would otherwise keep.
harness-nova-editor scenarios="nova-editor nova-editor-parts nova-editor-browser nova-editor-files nova-editor-history nova-editor-loadout nova-editor-power nova-editor-preview nova-editor-payload nova-editor-crew": harness-nova-editor-install
    target/release/ksp-harness --ksp-dir "{{harness_nova_full_dir}}" --run-dir target/ksp-harness-nova-full \
        --ksp-env NOVA_DEV_COMMANDS=1 --ksp-env NOVA_UI=1 run {{scenarios}}

# Nova's definitions with one more file, for a part KSP does not have: what
# nova-missing-part starts the server on.
harness_missing_part_dir := justfile_directory() / 'target/nova-missing-part-definitions'

# The ways Nova can fail to take charge, each in its own KSP: the server
# cannot be started, and the server dies in flight. Each logs the one error
# it is about, hence --allow-log-errors; the scenarios check that it is the
# only one. Between them, one that is not a failure: a definition for a part
# KSP does not have is a warning, and the game goes on.
harness-nova-failures: harness-nova-install
    target/release/ksp-harness --ksp-dir "{{harness_nova_dir}}" --run-dir target/ksp-harness-nova \
        --fast-boot stub-textures --ksp-env NOVA_SERVER_BIN=/nonexistent/nova-server run nova-no-server --allow-log-errors
    rm -rf "{{harness_missing_part_dir}}" && cp -R "{{harness_nova_dir}}/GameData/Nova/Data" "{{harness_missing_part_dir}}"
    printf 'part = "novaHarnessNoSuchPart"\ngroup = "structural.separation"\ndry_mass_kg = 1\n[structure]\nbreaking_force_kn = 22\nbreaking_torque_knm = 22\ncrash_tolerance_m_s = 9\n' > "{{harness_missing_part_dir}}/Parts/noSuchPart.toml"
    target/release/ksp-harness --ksp-dir "{{harness_nova_dir}}" --run-dir target/ksp-harness-nova \
        --fast-boot stub-textures --ksp-env NOVA_DEFINITIONS="{{harness_missing_part_dir}}" run nova-missing-part
    target/release/ksp-harness --ksp-dir "{{harness_nova_dir}}" --run-dir target/ksp-harness-nova \
        --fast-boot stub-textures run nova-server-lost --allow-log-errors

# The mod attached to a server it did not start (NOVA_SERVER_ATTACH, as
# GameData/Nova/attach.txt does on the laptop): the handshake and a launch
# against a server this recipe runs, KSP's log streamed to that server's
# data directory; then an address nothing listens on, and a setting with no
# port, each reported to the player.
harness-nova-attach: harness-nova-install server-build
    #!/usr/bin/env bash
    set -euo pipefail
    run="$PWD/target/ksp-harness-attach"
    rm -rf "$run" && mkdir -p "$run"
    log="$run/data/ksp.log"
    target/debug/nova-server --control-port 47610 --topics-port 47611 --token attachtest \
        --no-parent-watch --linger-secs 600 --dev-commands --data-dir "$run/data" \
        --gamedata "{{harness_nova_dir}}/GameData" > "$run/announcement.json" &
    server=$!
    trap 'kill $server 2>/dev/null || true' EXIT
    target/release/ksp-harness --ksp-dir "{{harness_nova_dir}}" --run-dir "$run/ksp" --fast-boot stub-textures \
        --ksp-env NOVA_SERVER_ATTACH=127.0.0.1:47610 --ksp-env NOVA_SERVER_TOKEN=attachtest run nova-connect nova-launch
    test -f "$log" || { echo "FAIL: KSP's log did not reach the server: no $log"; exit 1; }
    grep -q "attaching to nova-server at 127.0.0.1:47610" "$log" || { echo "FAIL: $log does not say the mod attached"; exit 1; }
    grep -q "connected to nova-server" "$log" || { echo "FAIL: $log does not say the mod connected"; exit 1; }
    grep -q "\[HighLogic\]: =* Scene Change" "$log" || { echo "FAIL: $log has none of stock's own lines"; exit 1; }
    echo "KSP's log reached the server: $log ($(wc -l < "$log") lines)"
    target/release/ksp-harness --ksp-dir "{{harness_nova_dir}}" --run-dir "$run/ksp" --fast-boot stub-textures \
        --ksp-env NOVA_SERVER_ATTACH=127.0.0.1:47619 --ksp-env NOVA_SERVER_TOKEN=attachtest run nova-no-server --allow-log-errors
    target/release/ksp-harness --ksp-dir "{{harness_nova_dir}}" --run-dir "$run/ksp" --fast-boot stub-textures \
        --ksp-env NOVA_SERVER_ATTACH=localhost run nova-no-server --allow-log-errors

# Regenerate the attach nodes checked in for servers that run with no KSP
# (server/nova-server/fixtures/extracted/attach-nodes.toml): boot KSP, and
# write out what its part loader compiled for the parts Nova simulates.
# `just extract-attach-nodes all <file>` writes every loaded part's instead
# (from the pruned test install: point KSP_HARNESS_NOVA_DIR at a full one
# with Nova.Client for all of stock).
extract-attach-nodes parts="simulated" out=(justfile_directory() / "server/nova-server/fixtures/extracted/attach-nodes.toml"): harness-nova-install
    NOVA_EXTRACT_OUT="{{out}}" NOVA_EXTRACT_PARTS="{{parts}}" target/release/ksp-harness --ksp-dir "{{harness_nova_dir}}" \
        --run-dir target/ksp-harness-nova --fast-boot stub-textures run nova-extract-nodes

# --- Release packaging ---

# Stage GameData/Nova/ into a zip for distribution. Includes:
#   Nova.Core.dll + Nova.dll
#   0Harmony.dll (KSP doesn't bundle Harmony)
#   Google.OrTools managed + osx-x64 native dylib
#   UI/ — Vite-built Dragonglass UI bundle (hud.js + chunks)
dist: (legacy-build "Release") ui-build
    #!/usr/bin/env bash
    set -euo pipefail
    stage=$(mktemp -d)
    root="$stage/GameData/Nova"
    mkdir -p "$root/UI"

    # Managed assemblies
    cp legacy/Nova.Core/build/Nova.Core.dll  "$root/"
    cp legacy/Nova/build/Nova.dll            "$root/"
    cp legacy/Nova/build/0Harmony.dll        "$root/"
    cp legacy/Nova.Core/build/Google.OrTools.dll "$root/"
    cp legacy/Nova.Core/build/Google.Protobuf.dll "$root/" 2>/dev/null || true
    cp legacy/Nova.Core/build/protobuf-net.dll "$root/" 2>/dev/null || true

    # OR-Tools native (osx-x64)
    ortools_native="${HOME}/.nuget/packages/google.ortools.runtime.osx-x64/9.8.3296/runtimes/osx-x64/native"
    if [ -d "$ortools_native" ]; then
        cp "$ortools_native"/*.dylib "$root/"
        # P/Invoke expects libgoogle-ortools-native.dylib (lib prefix);
        # the package ships google-ortools-native.dylib, so duplicate it.
        if [ -f "$root/google-ortools-native.dylib" ] && [ ! -f "$root/libgoogle-ortools-native.dylib" ]; then
            cp "$root/google-ortools-native.dylib" "$root/libgoogle-ortools-native.dylib"
        fi
    else
        echo "warning: OR-Tools native runtime not found at $ortools_native" >&2
    fi

    # UI bundle — Dragonglass importmap exposes these as @nova/<file>
    cp -R ui/apps/nova/dist/. "$root/UI/"

    cp LICENSE "$root/"

    mkdir -p release
    out="{{justfile_directory()}}/release/Nova.zip"
    rm -f "$out"
    cd "$stage" && zip -qr "$out" GameData/
    rm -rf "$stage"
    echo "Built → release/Nova.zip"

# Build and install into a KSP directory.
#   just install ~/KSP_osx
install ksp_path: dist
    #!/usr/bin/env bash
    set -euo pipefail
    ksp="{{ksp_path}}"
    if [ ! -d "$ksp" ]; then
        echo "error: KSP directory not found: $ksp" >&2
        exit 1
    fi
    rm -rf "$ksp/GameData/Nova"
    unzip -qo release/Nova.zip -d "$ksp"
    echo "Installed → $ksp/GameData/Nova"

# --- All ---

build: legacy-build plugins-build save-cli-build

check: build test
