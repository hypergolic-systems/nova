# Nova Parts (`build123d -> KSP`)

Core parametric KSP part authoring pipeline built on [build123d](https://build123d.readthedocs.io/).
Builds KSP-native `.mu` (format v4), shared procedural or artist-painted PNG/DDS textures, and
`PART` `.cfg` files with computed `DRAG_CUBE` entries — no Unity Editor or Blender required.

## Ownership & repo boundaries

Nova keeps **simulation identity** separate from **KSP visual/physics assets** (see `specs/part-data.md`):

- **`data/Parts/Nova/<name>.toml`** (hand-owned, checked in) — authoritative simulation design read by `nova-server` (`part`, `group`, `dry_mass_kg`, tanks, engines, power, thermal, science). Nothing is auto-generated into `data/`.
- **`parts/defs/*.py`** (checked in) — `build123d` geometry, materials, colliders, attach nodes, transforms, animations, variants, flag decals, and KSP physics fields (`crashTolerance`, `maxTemp`, etc.).
- **`parts/<name>/<name>.cfg`** (hand-written, checked in) — the `PART` config of a part whose config the pipeline cannot write (Nova's own modules, no stock category) or the server's tests read: `NovaPayload`, `NovaPayloadAdapter`, `NovaEvaporator`. Its `MODEL` is `Nova/Parts/Assets/<name>`, built from `defs/` by a builder that returns `model_only(...)`. Never load a stock model: a mod (ReStock) may take it away, and the part with it.
- **`parts/build/`** (gitignored, built by `just parts-build`) — generated `<name>.cfg`, `Assets/<name>.mu`, and `Assets/*.{png,dds}`. Installed to `GameData/Nova/Parts/` by `just client-install` and `just laptop` (excluding `.manifest.json`).
- **CI** (`.github/workflows/ci.yml`, `parts` job) runs `just parts-test` and `just parts-build` on every push/PR.

## Commands

From the repository root:

```sh
just parts-build                              # incremental build of all parts into parts/build/
just parts-build --force                      # force full rebuild
just parts-build --dds                        # build with native KSP DXT5 / DXT5nm DDS textures
just parts-build novaTruss                    # build one part
just parts-list                               # list part definitions in parts/defs/
just parts-render novaTruss                   # 2x2 shaded preview + collider/node overlay -> tmp/novaTruss-preview.png
just parts-export-glb novaTruss "" --unwrap   # export glTF (.glb) with xatlas UVs for Blender/Substance
just parts-inspect <file.mu>                  # inspect any KSP .mu model (generated or stock)
just parts-test                               # run unit and invariant tests
```

Export CAD geometry to STL for external CAD inspection:

```sh
cd parts && uv run nova-parts export-stl novaTruss -o ../tmp/novaTruss.stl
```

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
   `build_fn() -> KspPart`. Avoid `_` in `KspPart.name` (KSP rewrites `_` to `.` in
   `AvailablePart.name`).
2. Add the hand-owned Nova simulation definition at `data/Parts/Nova/<name>.toml` (and place
   its `group` in `data/Parts/groups.toml`).
3. Verify visually and structurally: `just parts-render myPart`, `just parts-build`, `just parts-test`.

Minimal example:

```python
from build123d import Cylinder
from nova_parts import AttachNode, BoxColliderSpec, KspPart, MeshPart, materials, primitives

def make_spacer() -> KspPart:
    ring = primitives.interface_ring(primitives.SIZE_1, 0.90, 0.25)
    return KspPart(
        name="novaSpacer",
        title="Nova 1.25m Spacer",
        description="Machined 1.25 m structural spacer ring.",
        meshes=(MeshPart("ring", ring, materials.BRUSHED_ALUMINUM, uv_projection="cylindrical"),),
        colliders=(BoxColliderSpec("col", (0.0, 0.0, 0.0), (1.1, 1.1, 0.25)),),
        attach_nodes=(
            AttachNode("stack_top", (0.0, 0.0, 0.125), (0.0, 0.0, 1.0), size=1),
            AttachNode("stack_bottom", (0.0, 0.0, -0.125), (0.0, 0.0, -1.0), size=1),
        ),
        dry_mass_kg=35.0,
    )

PARTS = {"novaSpacer": make_spacer}
```

## Texturing

Three tiers are built into the pipeline:

1. **CAD-aware UVs, per-face materials, & rich procedural textures**
   - `MeshPart.uv_projection`: `"box"` (triplanar metric, default), seam-safe `"cylindrical"` (tanks, adapters, nozzles — wraps `u = θ/2π` with planar end caps), `"planar"` (solar wings, flags), and `"ocp"` (OpenCascade native surface UVs).
   - `split_faces_by_material(shape, ...)`: partitions a single `build123d` solid into per-material `MeshPart`s by `face.label` or predicate rules without cutting solids manually.
   - Procedural styles (`TextureSpec.style`): `anodized_metal`, `brushed_aluminum`, `white_paint`, `panel_sheet` (seams, recessed grooves, rivets, optional horizontal `stripe_bands`), `solar_grid`, `crinkled_foil` (MLI), `carbon_weave`, and `solid`.
   - Shared presets in `nova_parts.materials`: `ANODIZED_CHARCOAL`, `BRUSHED_ALUMINUM`, `TITANIUM`, `WHITE_THERMAL`, `HULL_WHITE_PANELS`, `HULL_ORANGE_FOAM`, `GOLD_MLI`, `DARK_COMPOSITE`, `SOLAR_CELL`, `NOZZLE_CARBON`.
2. **Automatic UV atlas & geometry baking (`BakeSpec`)**
   - Setting `bake=BakeSpec(...)` on a `KspPart` unwraps visual meshes with `xatlas` into a single non-overlapping `[0, 1]^2` atlas, bakes multi-view Fibonacci-sphere hemisphere ambient occlusion, sharp convex edge wear, and concave crevice darkening over per-material procedural textures, applies gutter dilation, and emits a single baked draw call (`Assets/<name>_baked.{png|dds}` + `_NRM`).
3. **Artist painting & KSP shader/module features**
   - `just parts-export-glb <part> [out] --unwrap` exports a glTF 2.0 `.glb` with clean UVs and material slots for Blender / Substance Painter / ArmorPaint; reference painted maps back via `MaterialSpec(texture=Path(...), normal_texture=Path(...))`.
   - `--dds` encodes KSP-native DXT5 albedo+gloss and DXT5nm normal maps (`R=G=B=ny, A=nx`, `DDPF_NORMAL` flag, vertical flip, full mipmaps) for fast KSP loading.
   - `MaterialSpec` supports `KSP/Emissive/*` (`emissive_texture`, `emissive_color`); `KspPart` supports `VariantSpec` (`ModulePartVariants`) and `FlagDecalSpec` + `primitives.flag_quad(...)` (`FlagDecal`).

## Transforms & animations

- **Empty & nested transforms (`TransformSpec`)**: add named KSP transforms (`thrustTransform`, `suncatcher`, `dockingNode`, or hierarchical hinge pivots with nested `meshes`/`colliders`/`children`) directly in CAD coordinates.
- **Deployable animations (`AnimationSpec`)**: build `AnimationClipSpec` clips using `rotation_curves(path, axis_cad, [(t, deg), ...])` (with automatic CAD→Unity quaternion conversion and shortest-arc continuity) and `translation_curves(path, [(t, (x, y, z)), ...])`.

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
- `defs/evaporator.py` — The Coolant Evaporator's model.
- `defs/payload.py` — The Payload's and the Payload Adapter's seed models: their default shapes (read from `data/Parts/Nova`) and materials. They are procedural: `NovaShapeModule` (`plugins/Nova.Client/Shapes.cs`) draws any other shape, in the seed's material.
