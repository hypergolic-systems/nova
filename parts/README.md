# Nova Parts (`build123d -> KSP`)

Core parametric KSP part authoring pipeline built on [build123d](https://build123d.readthedocs.io/).
Builds KSP-native `.mu` (format v4), shared procedural/custom PNG textures, and `PART` `.cfg`
files with computed `DRAG_CUBE` entries — no Unity Editor or Blender required.

## Commands

From the repository root:

```sh
just parts-build               # incremental build of all parts into parts/build/
just parts-build --force       # force full rebuild
just parts-build --dds         # build with native KSP DXT5 / DXT5nm DDS textures
just parts-build novaTruss     # build one part
just parts-list                # list part definitions in parts/defs/
just parts-render novaTruss    # render 2x2 engineering preview sheet -> tmp/novaTruss-preview.png
just parts-export-glb novaTruss "" --unwrap  # export glTF (.glb) with xatlas UVs for Blender/Substance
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

## Texturing

Three tiers are built into the pipeline:

1. **CAD-aware UVs, per-face materials, & rich procedural textures** — `MeshPart.uv_projection` supports `"box"`, seam-safe `"cylindrical"` (tanks/adapters/nozzles), `"planar"` (solar wings/flags), and `"ocp"` (native OpenCascade surface UV). Use `split_faces_by_material(...)` to assign different materials to B-Rep faces of a single solid without cutting geometry. Built-in procedural styles include `anodized_metal`, `brushed_aluminum`, `white_paint`, `panel_sheet` (seams, rivets, paint bands), `solar_grid`, `crinkled_foil` (MLI), and `carbon_weave`.
2. **Automatic UV atlas & geometry baking (`BakeSpec`)** — Setting `bake=BakeSpec(...)` on a `KspPart` unwraps all visual meshes with `xatlas` into a single non-overlapping `[0, 1]^2` atlas, bakes multi-view hemisphere ambient occlusion, sharp convex edge wear, and concave crevice darkening over per-material procedural textures, and emits a single draw-call baked albedo+gloss and normal map with gutter dilation.
3. **Artist painting & KSP texture features** — `just parts-export-glb <part> [out] --unwrap` exports a glTF 2.0 `.glb` with clean UVs for Blender/Substance/ArmorPaint; feed painted PNG/DDS maps back via `MaterialSpec(texture=Path(...))`. Pass `--dds` to encode KSP-native DXT5 / DXT5nm DDS with full mipmaps. `MaterialSpec` supports `KSP/Emissive/*` shaders, and `KspPart` supports `VariantSpec` (`ModulePartVariants`) and `FlagDecalSpec` (`FlagDecal`).

## Module layout

- `nova_parts/mu.py` — Pure-Python KSP `.mu` v4 binary writer and reader (meshes, materials, textures, colliders, animations; verified against KSP 1.12.5 `PartReader.cs`).
- `nova_parts/tessellate.py` — OpenCascade B-Rep face tessellation with analytical smooth normals, box/cylindrical/planar/OCP UVs, and tangents.
- `nova_parts/primitives.py` — Standard KSP bulkhead sizes (`SIZE_0`–`SIZE_4`), reusable CAD primitives, and `flag_quad`.
- `nova_parts/materials.py` — Shared Nova aerospace material & texture palette.
- `nova_parts/textures.py` — Deterministic procedural albedo+gloss and tangent-space normal map generators.
- `nova_parts/atlas.py` — Automatic `[0, 1]^2` UV atlas unwrapping via `xatlas`.
- `nova_parts/bake.py` — Multi-view hemisphere AO, convex edge-wear / concave crevice curvature, and atlas compositor with gutter dilation.
- `nova_parts/dds.py` — Vectorized pure-numpy KSP DDS (DXT1 / DXT5 / DXT5nm) encoder with mipmaps (verified against `DatabaseLoaderTexture_DDS.cs`).
- `nova_parts/export_glb.py` — glTF 2.0 `.glb` artist exporter.
- `nova_parts/animate.py` — CAD-space rotation/translation keyframe helpers for Unity `Animation` clips.
- `nova_parts/drag_cube.py` — Orthographic mesh rasterizer emitting KSP `DRAG_CUBE` nodes.
- `nova_parts/render.py` — Fast pure-Python 2×2 shaded contact-sheet preview renderer with collider & attach-node overlay.
- `nova_parts/part.py` — Declarative `KspPart` / `TransformSpec` / `ColliderSpec` / `VariantSpec` / `FlagDecalSpec` builder and `split_faces_by_material`.
- `nova_parts/cli.py` — `nova-parts` CLI with SHA-256 incremental build caching.
- `defs/truss.py` — Demo structural spaceframe truss (`novaTruss`).
