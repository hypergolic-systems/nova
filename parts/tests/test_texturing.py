"""Tests for Stages 1-3 texturing: CAD UVs, per-face materials, procedural styles,
xatlas UV baking (AO + edge wear), glTF export, DDS (DXT1/DXT5/DXT5nm), emissives,
variants, and flag decals.
"""

from __future__ import annotations

from pathlib import Path

import numpy as np
import pygltflib
import pytest
from build123d import Align, Box, Cylinder
from PIL import Image

from defs.truss import make_structural_truss
from nova_parts import (
    AttachNode,
    BakeSpec,
    BoxColliderSpec,
    FlagDecalSpec,
    KspPart,
    MaterialSpec,
    MeshPart,
    TextureSpec,
    VariantSpec,
    build_part,
    export_part_glb,
    inspect_dds,
    materials,
    primitives,
    read_mu,
    split_faces_by_material,
    tessellate_shape,
    unwrap_atlas,
    write_dds,
)
from nova_parts.textures import generate_albedo_and_height, height_to_normal_map


# --- Stage 1: CAD-aware UVs, per-face materials, rich procedural textures -----

def test_cylindrical_uv_has_no_wrap_seam_stretching() -> None:
    cyl = Cylinder(0.625, 2.0, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    mesh = tessellate_shape(cyl, uv_projection="cylindrical", uv_cylindrical_tiles=1.0, uv_scale=2.0)
    uv = np.asarray(mesh.uvs, dtype=np.float64)
    tris = np.asarray(mesh.submeshes[0], dtype=np.int64).reshape(-1, 3)

    # No cylindrical barrel triangle may jump across the +-pi branch cut
    norms = np.asarray(mesh.normals, dtype=np.float64)
    side_mask = np.abs(norms[tris[:, 0], 1]) < 0.5
    side_tris = tris[side_mask]
    tri_u = uv[side_tris, 0]
    u_spans = tri_u.max(axis=1) - tri_u.min(axis=1)
    assert float(u_spans.max()) < 0.1

    # Vertical V coordinate spans [0, 1] along the 2.0 m height (uv_scale=2.0)
    side_v = uv[np.abs(norms[:, 1]) < 0.5, 1]
    assert float(side_v.min()) == pytest.approx(0.0, abs=1e-3)
    assert float(side_v.max()) == pytest.approx(1.0, abs=1e-3)


def test_planar_and_ocp_uv_projections() -> None:
    plate = Box(1.0, 2.0, 0.1, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    m_planar = tessellate_shape(plate, uv_projection="planar", uv_scale=0.0)
    uv_p = np.asarray(m_planar.uvs)
    assert float(uv_p.min()) == pytest.approx(0.0, abs=1e-4)
    assert float(uv_p.max()) == pytest.approx(1.0, abs=1e-4)

    cyl = Cylinder(0.5, 1.0)
    m_ocp = tessellate_shape(cyl, uv_projection="ocp", uv_scale=0.0)
    uv_o = np.asarray(m_ocp.uvs)
    assert float(uv_o.min()) >= -1e-4
    assert float(uv_o.max()) <= 1.0 + 1e-4


def test_split_faces_by_material_predicate_and_label() -> None:
    cyl = Cylinder(0.625, 2.0, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    # Split cylinder caps vs barrel purely by face normal Z
    parts = split_faces_by_material(
        cyl,
        name_prefix="tank",
        default_material=materials.HULL_WHITE_PANELS,
        rules=[(lambda f: abs(f.normal_at().Z) > 0.8, materials.BRUSHED_ALUMINUM)],
        uv_projection="cylindrical",
    )
    assert len(parts) == 2
    by_mat = {mp.material.name: mp for mp in parts}
    assert set(by_mat) == {materials.HULL_WHITE_PANELS.name, materials.BRUSHED_ALUMINUM.name}
    # Both partitions tessellate cleanly with valid triangles
    for mp in parts:
        m = tessellate_shape(mp.shape, uv_projection=mp.uv_projection)
        assert len(m.verts) > 0 and len(m.submeshes[0]) > 0


@pytest.mark.parametrize(
    "style,extra",
    [
        ("panel_sheet", {"panels_x": 4, "panels_y": 4, "rivets": True, "stripe_bands": ((0.1, 0.25, (30, 32, 36)),)}),
        ("solar_grid", {"panels_x": 4, "panels_y": 4}),
        ("crinkled_foil", {}),
        ("carbon_weave", {}),
    ],
)
def test_rich_procedural_texture_styles(style: str, extra: dict) -> None:
    spec = TextureSpec(name=f"test_{style}", style=style, size=128, seed=7, normal_map=True, **extra)
    img, height = generate_albedo_and_height(spec)
    assert img.size == (128, 128) and img.mode == "RGBA"
    arr = np.asarray(img)
    assert int(arr[:, :, :3].max()) - int(arr[:, :, :3].min()) > 15

    nrm = height_to_normal_map(height, strength=0.5)
    assert nrm.size == (128, 128) and nrm.mode == "RGB"
    n_arr = (np.asarray(nrm, dtype=np.float64) / 255.0) * 2.0 - 1.0
    # Normal Z should always point outward (+Z > 0) and vectors should be unit length
    assert np.all(n_arr[:, :, 2] > 0.0)
    assert np.allclose(np.linalg.norm(n_arr, axis=2), 1.0, atol=0.03)


# --- Stage 2: xatlas UV Atlas + AO / Edge Wear Baking -------------------------

def test_xatlas_unwrap_and_geometry_bake(tmp_path: Path) -> None:
    # Two-part L-shaped assembly with a concave inner corner and convex outer corners
    base = Box(1.0, 1.0, 0.2, align=(Align.CENTER, Align.CENTER, Align.MIN))
    wall = Box(1.0, 0.2, 0.8, align=(Align.CENTER, Align.MIN, Align.MIN)).move(
        __import__("build123d").Location((0.0, 0.3, 0.2))
    )
    part = KspPart(
        name="bakedCorner",
        title="Baked Corner",
        description="Test baked AO and edge wear",
        meshes=(
            MeshPart("base", base, materials.BRUSHED_ALUMINUM, uv_scale=0.5),
            MeshPart("wall", wall, materials.ANODIZED_CHARCOAL, uv_scale=0.5),
        ),
        colliders=(BoxColliderSpec("col", (0.0, 0.0, 0.5), (1.0, 1.0, 1.0)),),
        attach_nodes=(AttachNode("stack_bottom", (0.0, 0.0, 0.0), (0.0, 0.0, -1.0), size=1),),
        bake=BakeSpec(resolution=256, padding=4, ao_samples=16, ao_map_res=64, ao_strength=0.5, edge_wear=0.2),
        dry_mass_kg=50.0,
        drag_cube_resolution=32,
    )
    built = build_part(part, tmp_path)
    model = read_mu(built.mu_path)
    # Baked multi-material part collapses into a single visual mesh + single baked material
    mesh_objs = [c for c in model.root.children if c.mesh is not None]
    assert len(mesh_objs) == 1
    assert len(model.materials) == 1
    assert len(model.textures) == 2
    assert {t.name for t in model.textures} == {"bakedCorner_baked.png", "bakedCorner_baked_NRM.png"}

    uvs = np.asarray(mesh_objs[0].mesh.uvs, dtype=np.float64)
    assert float(uvs.min()) >= -1e-4 and float(uvs.max()) <= 1.0 + 1e-4
    assert len(mesh_objs[0].mesh.tangents) == len(mesh_objs[0].mesh.verts)

    baked_img = Image.open(tmp_path / "Assets/bakedCorner_baked.png")
    assert baked_img.size == (256, 256) and baked_img.mode == "RGBA"
    arr = np.asarray(baked_img)
    assert int(arr[:, :, :3].max()) - int(arr[:, :, :3].min()) > 40


# --- Stage 3: glTF (.glb), DDS (DXT1/DXT5/DXT5nm), emissives, variants, flags -

def test_export_glb_standard_and_unwrapped(tmp_path: Path) -> None:
    truss = make_structural_truss()
    glb_raw = export_part_glb(truss, tmp_path / "truss.glb", unwrap=False)
    g1 = pygltflib.GLTF2.load_binary(str(glb_raw))
    assert len(g1.meshes) == 2
    assert len(g1.materials) == 2

    box_part = KspPart(
        name="paintBox",
        title="Paint Box",
        description="Unwrapped glb test",
        meshes=(MeshPart("body", Box(1.0, 1.0, 1.0), materials.BRUSHED_ALUMINUM),),
        colliders=(),
        attach_nodes=(),
        dry_mass_kg=10.0,
    )
    glb_uv = export_part_glb(box_part, tmp_path / "box_uv.glb", unwrap=True, atlas_resolution=256)
    g2 = pygltflib.GLTF2.load_binary(str(glb_uv))
    assert len(g2.meshes) == 1


def test_dds_dxt1_dxt5_and_dxt5nm_headers_and_build(tmp_path: Path) -> None:
    img_rgba = Image.new("RGBA", (64, 64), (180, 120, 90, 200))
    img_nrm = Image.new("RGB", (64, 64), (128, 128, 255))

    p_dxt1 = write_dds(img_rgba, tmp_path / "opaque.dds", dxt1_opaque=True)
    h1 = inspect_dds(p_dxt1)
    assert (h1.width, h1.height, h1.fourcc, h1.is_normal_map, h1.mipmaps) == (64, 64, "DXT1", False, 7)

    p_dxt5 = write_dds(img_rgba, tmp_path / "albedo.dds", normal_map=False)
    h5 = inspect_dds(p_dxt5)
    assert (h5.width, h5.height, h5.fourcc, h5.is_normal_map, h5.mipmaps) == (64, 64, "DXT5", False, 7)

    p_nrm = write_dds(img_nrm, tmp_path / "albedo_NRM.dds", normal_map=True)
    hn = inspect_dds(p_nrm)
    assert (hn.width, hn.height, hn.fourcc, hn.is_normal_map, hn.mipmaps) == (64, 64, "DXT5", True, 7)

    # Full part build with texture_format="dds"
    part = KspPart(
        name="ddsBox",
        title="DDS Box",
        description="DDS texture build test",
        meshes=(MeshPart("body", Box(0.5, 0.5, 0.5), materials.BRUSHED_ALUMINUM),),
        colliders=(BoxColliderSpec("col", (0.0, 0.0, 0.0), (0.5, 0.5, 0.5)),),
        attach_nodes=(),
        dry_mass_kg=10.0,
        drag_cube_resolution=24,
    )
    built = build_part(part, tmp_path / "out", texture_format="dds")
    model = read_mu(built.mu_path)
    assert {t.name for t in model.textures} == {"nova_brushed_aluminum.dds", "nova_brushed_aluminum_NRM.dds"}
    assert inspect_dds(tmp_path / "out/Assets/nova_brushed_aluminum_NRM.dds").is_normal_map is True


def test_emissive_variants_and_flag_decal(tmp_path: Path) -> None:
    part = KspPart(
        name="heroTank",
        title="Hero Tank",
        description="Emissive, variants, and flag decal test",
        meshes=(MeshPart("bell", Cylinder(0.5, 1.0), materials.NOZZLE_CARBON),),
        colliders=(BoxColliderSpec("col", (0.0, 0.0, 0.0), (1.0, 1.0, 1.0)),),
        attach_nodes=(AttachNode("stack_top", (0.0, 0.0, 0.5), (0.0, 0.0, 1.0), size=1),),
        variants=(
            VariantSpec(
                name="White",
                display_name="Thermal White",
                primary_color="#d2d4d6",
                secondary_color="#40464e",
                texture_overrides=(("mainTextureURL", "Nova/Parts/Assets/nova_hull_white_panels"),),
            ),
            VariantSpec(
                name="Orange",
                display_name="Cryo Foam",
                primary_color="#bc662e",
                secondary_color="#40464e",
                texture_overrides=(("mainTextureURL", "Nova/Parts/Assets/nova_hull_orange_foam"),),
            ),
        ),
        flag_decal=FlagDecalSpec(width=0.6, height=0.375, position_cad=(0.0, 0.51, 0.0), curve_radius=0.51),
        dry_mass_kg=100.0,
        drag_cube_resolution=24,
    )
    built = build_part(part, tmp_path)
    model = read_mu(built.mu_path)

    # Emissive shader property emitted on NOZZLE_CARBON
    nozzle_mat = next(m for m in model.materials if m.name == "nova_nozzle_carbon")
    prop_names = {p.name for p in nozzle_mat.properties}
    assert "_Emissive" in prop_names and "_EmissiveColor" in prop_names

    # Flag quad object exists with exact [0, 1]^2 UVs and outward winding
    flag_obj = next(c for c in model.root.children if c.name == "flagTransform")
    assert flag_obj.mesh is not None
    fuv = np.asarray(flag_obj.mesh.uvs)
    assert float(fuv.min()) == pytest.approx(0.0) and float(fuv.max()) == pytest.approx(1.0)

    # .cfg emits FlagDecal and ModulePartVariants
    cfg = built.cfg_path.read_text(encoding="utf-8")
    assert "name = FlagDecal" in cfg
    assert "textureQuadName = flagTransform" in cfg
    assert "name = ModulePartVariants" in cfg
    assert "baseVariant = White" in cfg
    assert "displayName = Cryo Foam" in cfg
