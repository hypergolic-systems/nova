# Nova Parts (`build123d -> KSP`)

Core parametric KSP part authoring pipeline built on [build123d](https://build123d.readthedocs.io/).
Builds KSP-native `.mu` (format v4), shared procedural/custom PNG textures, and `PART` `.cfg`
files with computed `DRAG_CUBE` entries — no Unity Editor or Blender required.

## Commands

From the repository root:

```sh
just parts-build               # incremental build of all parts into parts/build/
just parts-build --force       # force full rebuild
just parts-build novaTruss     # build one part
just parts-list                # list part definitions in parts/defs/
just parts-render novaTruss    # render 2x2 engineering preview sheet -> tmp/novaTruss-preview.png
just parts-inspect <file.mu>   # inspect any KSP .mu model (generated or stock)
just parts-test                # run unit and invariant tests
```

Export CAD geometry to STL for external CAD inspection:

```sh
cd parts && uv run nova-parts export-stl novaTruss -o ../tmp/novaTruss.stl
```

`just client-install <ksp>` and `just laptop` run `parts-build` and install `parts/build/` into
`GameData/Nova/Parts/` (excluding the build cache `.manifest.json`).

## Output layout & texture sharing

Generated assets mirror Squad's modern shared-asset layout:

```text
parts/build/                        -> installed as GameData/Nova/Parts/
  novaTruss.cfg                     # MODEL { model = Nova/Parts/Assets/novaTruss }
  Assets/
    novaTruss.mu
    nova_anodized_charcoal.png      # shared across every part using materials.ANODIZED_CHARCOAL
    nova_anodized_charcoal_NRM.png
    nova_brushed_aluminum.png
    nova_brushed_aluminum_NRM.png
```

Placing `.mu` models and shared palette textures together in `Assets/` lets every Nova part
reuse textures in Unity GPU memory with zero duplication and zero `Texture not found` errors.

## Coordinate convention

Author geometry, attach nodes, colliders, transforms, and animations in build123d's native
**right-handed Z-up** frame (metres by default; set `cad_scale = 0.001` if modelling in mm):

- `+X`: right
- `+Y`: forward
- `+Z`: up (KSP stack axis)

The pipeline converts to Unity/KSP's **left-handed Y-up** frame via `(x, y, z) -> (x, z, y)`
with matching triangle winding and quaternion sign conversion.

## Adding a part

1. Add a module under `parts/defs/<module>.py` exporting `PARTS = {"myPart": build_fn}` where
   `build_fn() -> KspPart`. Reuse `nova_parts.primitives` (standard bulkhead rings, struts,
   collars, domes, bolts, plates), `nova_parts.materials` (shared aerospace palette), and
   `nova_parts.animate` (deployable rotation/translation clips). Avoid `_` in `KspPart.name`.
2. Add the hand-owned Nova simulation definition at `data/Parts/Nova/<name>.toml` (never
   auto-generated — see `specs/part-data.md`).
3. Run `just parts-render myPart`, `just parts-build`, and `just parts-test`.

## Module layout

- `nova_parts/mu.py` — Pure-Python KSP `.mu` v4 binary writer and reader (meshes, materials, textures, colliders, animations; verified against KSP 1.12.5 `PartReader.cs`).
- `nova_parts/tessellate.py` — OpenCascade B-Rep face tessellation with analytical smooth normals, box UVs, and tangents.
- `nova_parts/primitives.py` — Standard KSP bulkhead sizes (`SIZE_0`–`SIZE_4`) and reusable CAD primitives.
- `nova_parts/materials.py` — Shared Nova aerospace material & texture palette.
- `nova_parts/textures.py` — Deterministic procedural albedo+gloss and tangent-space normal map generators.
- `nova_parts/animate.py` — CAD-space rotation/translation keyframe helpers for Unity `Animation` clips.
- `nova_parts/drag_cube.py` — Orthographic mesh rasterizer emitting KSP `DRAG_CUBE` nodes.
- `nova_parts/render.py` — Fast pure-Python 2×2 shaded contact-sheet preview renderer with collider & attach-node overlay.
- `nova_parts/part.py` — Declarative `KspPart` / `TransformSpec` / `ColliderSpec` builder.
- `nova_parts/cli.py` — `nova-parts` CLI with SHA-256 incremental build caching.
- `defs/truss.py` — Demo structural spaceframe truss (`novaTruss`).
