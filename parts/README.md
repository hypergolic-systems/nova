# Nova Parts (`build123d -> KSP`)

Parametric KSP part authoring pipeline built on [build123d](https://build123d.readthedocs.io/).
Generates KSP-native `.mu` (format v4), procedural/copied PNG textures, and `PART` `.cfg`
files with computed `DRAG_CUBE` entries — no Unity Editor or Blender required.

## Usage

From the repository root:

```sh
just parts-build              # build all parts into parts/build/<name>/
just parts-build novaTruss    # build one part
just parts-list               # list part definitions in parts/defs/
just parts-test               # run Python unit and invariant tests
just parts-inspect <file.mu>  # inspect any KSP .mu file
```

Export CAD geometry to STL for external inspection:

```sh
cd parts && uv run nova-parts export-stl novaTruss -o ../tmp/novaTruss.stl
```

`just client-install <ksp>` and `just laptop` build and install `parts/build/` into
`GameData/Nova/Parts/`.

## Coordinate convention

Author geometry, attach nodes, colliders, and named transforms in build123d's native
**right-handed Z-up** frame (metres by default; set `cad_scale = 0.001` if modelling in mm):

- `+X`: right
- `+Y`: forward
- `+Z`: up (KSP stack axis)

The pipeline converts to Unity/KSP's **left-handed Y-up** frame via `(x, y, z) -> (x, z, y)`
and flips triangle winding so outward normals match Unity's clockwise front-face rule.

## Adding a part

1. Add a module under `parts/defs/<module>.py` exporting `PARTS = {"myPart": build_fn}` where
   `build_fn() -> KspPart`. Avoid `_` in `KspPart.name` (KSP rewrites `_` to `.`).
2. Add the hand-owned Nova simulation definition at `data/Parts/Nova/<name>.toml` (never
   auto-generated — see `specs/part-data.md`).
3. Run `just parts-build` and `just parts-test`.

## Layout

- `nova_parts/mu.py` — Pure-Python KSP `.mu` v4 binary writer and reader (verified against KSP 1.12.5 `PartReader.cs`).
- `nova_parts/tessellate.py` — OpenCascade B-Rep face tessellation with analytical smooth normals, box UVs, and tangents.
- `nova_parts/textures.py` — Deterministic procedural albedo+gloss and normal map generators.
- `nova_parts/drag_cube.py` — Orthographic mesh rasterizer emitting KSP `DRAG_CUBE` nodes (required for headless KSP boot).
- `nova_parts/part.py` — Declarative `KspPart` specification and `.cfg`/`.mu` builder.
- `nova_parts/cli.py` — `nova-parts` CLI.
- `defs/truss.py` — Demo part: `novaTruss` (1.25 m × 2.0 m structural spaceframe truss).
