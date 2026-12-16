"""Invariant tests for tessellation, drag cubes, textures, and deterministic builds."""

from __future__ import annotations

from pathlib import Path

import numpy as np
import pytest
from build123d import Align, Axis, Box, Cylinder, chamfer

from PIL import Image

from nova_parts import (
    AnimationClipSpec,
    AnimationSpec,
    AttachNode,
    BoxColliderSpec,
    KspPart,
    MaterialSpec,
    MeshPart,
    TextureSpec,
    TransformSpec,
    build_part,
    cad_to_unity_point,
    compute_drag_cube,
    materials,
    primitives,
    read_mu,
    render_part_preview,
    rotation_curves,
    tessellate_shape,
    translation_curves,
)
from nova_parts.animate import cad_axis_angle_to_unity_quat
from nova_parts.cli import main as cli_main


def _assert_outward_unity_winding(verts: list[tuple[float, float, float]], normals: list[tuple[float, float, float]], submeshes: list[list[int]]) -> None:
    v = np.asarray(verts, dtype=np.float64)
    n = np.asarray(normals, dtype=np.float64)
    # Every vertex normal must be unit length
    lengths = np.linalg.norm(n, axis=1)
    assert np.allclose(lengths, 1.0, atol=1e-4)

    total = 0
    for sub in submeshes:
        tris = np.asarray(sub, dtype=np.int64).reshape(-1, 3)
        e1 = v[tris[:, 1]] - v[tris[:, 0]]
        e2 = v[tris[:, 2]] - v[tris[:, 0]]
        cross = np.cross(e1, e2)
        navg = n[tris[:, 0]] + n[tris[:, 1]] + n[tris[:, 2]]
        dots = np.einsum("ij,ij->i", cross, navg)
        assert np.all(dots > 0.0), f"Found {int(np.count_nonzero(dots <= 0))} inverted/degenerate triangles"
        total += len(tris)
    assert total > 0


def test_tessellate_invariants_across_primitives_and_transforms() -> None:
    box = Box(1.0, 2.0, 3.0, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    rot_box = box.rotate(Axis.Z, 37.0).rotate(Axis.X, 19.0)
    ring = Cylinder(0.625, 0.2) - Cylinder(0.4, 0.3)
    chamfered = chamfer(box.edges(), length=0.05)

    for shape in (box, rot_box, ring, chamfered):
        mesh = tessellate_shape(shape, include_tangents=True)
        _assert_outward_unity_winding(mesh.verts, mesh.normals, mesh.submeshes)
        assert len(mesh.uvs) == len(mesh.verts)
        assert len(mesh.tangents) == len(mesh.verts)
        # Tangents must be unit-length and orthogonal to normals
        t = np.asarray(mesh.tangents, dtype=np.float64)
        n = np.asarray(mesh.normals, dtype=np.float64)
        assert np.allclose(np.linalg.norm(t[:, :3], axis=1), 1.0, atol=1e-3)
        assert np.all(np.abs(np.einsum("ij,ij->i", t[:, :3], n)) < 1e-3)
        assert np.all(np.isin(t[:, 3], (-1.0, 1.0)))


def test_axis_mapping_cad_z_up_to_unity_y_up() -> None:
    # CAD: X=1, Y=2, Z=3 -> Unity: X=1, Y=3, Z=2
    shape = Box(1.0, 2.0, 3.0, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    mesh = tessellate_shape(shape)
    v = np.asarray(mesh.verts)
    extents = v.max(axis=0) - v.min(axis=0)
    assert extents == pytest.approx([1.0, 3.0, 2.0], abs=1e-4)


def test_drag_cube_matches_analytic_box() -> None:
    # CAD (1, 2, 3) -> Unity (sx=1, sy=3, sz=2)
    # Face areas: +-X = 3*2 = 6 m^2, +-Y = 1*2 = 2 m^2, +-Z = 1*3 = 3 m^2
    shape = Box(1.0, 2.0, 3.0, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    mesh = tessellate_shape(shape)
    dc = compute_drag_cube([mesh], resolution=64)

    expected_areas = [6.0, 6.0, 2.0, 2.0, 3.0, 3.0]
    for (area, drag, _depth), want_area in zip(dc.faces, expected_areas, strict=True):
        assert area == pytest.approx(want_area, rel=0.05)
        assert drag == pytest.approx(1.0, abs=0.02)
    assert dc.center == pytest.approx((0.0, 0.0, 0.0), abs=1e-4)
    assert dc.size == pytest.approx((1.0, 3.0, 2.0), abs=1e-4)


def test_build_part_is_deterministic(tmp_path: Path) -> None:
    mat = MaterialSpec(
        name="det_mat",
        shader="KSP/Specular",
        texture=TextureSpec(name="det_tex", style="anodized_metal", size=64, seed=7),
    )
    part = KspPart(
        name="detBox",
        title="Deterministic Box",
        description="Test part",
        meshes=(MeshPart(name="body", shape=Box(1.0, 1.0, 1.0), material=mat),),
        colliders=(BoxColliderSpec(name="col", center_cad=(0.0, 0.0, 0.0), size_cad=(1.0, 1.0, 1.0)),),
        attach_nodes=(AttachNode("stack_top", (0.0, 0.0, 0.5), (0.0, 0.0, 1.0), size=1),),
        dry_mass_kg=50.0,
        drag_cube_resolution=32,
    )

    b1 = build_part(part, tmp_path / "run1")
    b2 = build_part(part, tmp_path / "run2")

    assert b1.mu_path.read_bytes() == b2.mu_path.read_bytes()
    assert b1.cfg_path.read_text() == b2.cfg_path.read_text()
    assert [p.read_bytes() for p in b1.texture_paths] == [p.read_bytes() for p in b2.texture_paths]


def test_cad_axis_angle_to_unity_quat_matches_point_transform() -> None:
    # Rotating CAD (1, 0, 0) by +90 deg around +Z gives CAD (0, 1, 0) -> Unity (0, 0, 1).
    qx, qy, qz, qw = cad_axis_angle_to_unity_quat((0.0, 0.0, 1.0), 90.0)
    q_vec = np.array([qx, qy, qz])
    v = np.array(cad_to_unity_point(1.0, 0.0, 0.0))
    # Unity quaternion vector rotation: v + 2*qw*(q x v) + 2*(q x (q x v))
    t = 2.0 * np.cross(q_vec, v)
    v_rot = v + qw * t + np.cross(q_vec, t)
    assert v_rot == pytest.approx(cad_to_unity_point(0.0, 1.0, 0.0), abs=1e-6)


def test_animation_and_hierarchy_in_part_build(tmp_path: Path) -> None:
    wing = primitives.panel_plate(0.4, 1.0, 0.03, bevel=0.004)
    curves = tuple(
        rotation_curves("hinge", (0.0, 1.0, 0.0), [(0.0, 0.0), (1.5, 90.0), (3.0, 200.0)])
        + translation_curves("hinge", [(0.0, (0.0, 0.0, 0.0)), (3.0, (0.0, 0.0, 0.5))])
    )
    # Check quaternion shortest-arc continuity across 0 -> 90 -> 200 deg
    rot_curves = curves[:4]
    for i in range(len(rot_curves[0].keys) - 1):
        q0 = np.array([c.keys[i].value for c in rot_curves])
        q1 = np.array([c.keys[i + 1].value for c in rot_curves])
        assert float(np.dot(q0, q1)) >= 0.0

    part = KspPart(
        name="animPanel",
        title="Animated Panel",
        description="Test deployable panel",
        meshes=(MeshPart("base", primitives.collar(0.15, 0.1), materials.BRUSHED_ALUMINUM),),
        colliders=(BoxColliderSpec("col_base", (0.0, 0.0, 0.0), (0.3, 0.3, 0.1)),),
        attach_nodes=(AttachNode("stack_bottom", (0.0, 0.0, -0.05), (0.0, 0.0, -1.0), size=0),),
        transforms=(
            TransformSpec(
                name="hinge",
                position_cad=(0.15, 0.0, 0.0),
                meshes=(MeshPart("wing", wing, materials.SOLAR_CELL),),
            ),
        ),
        animation=AnimationSpec(clips=(AnimationClipSpec(name="Deploy", curves=curves),)),
        dry_mass_kg=12.0,
        drag_cube_resolution=32,
    )
    built = build_part(part, tmp_path)
    model = read_mu(built.mu_path)
    assert model.root.animation is not None
    assert [c.name for c in model.root.animation.clips] == ["Deploy"]
    assert len(model.root.animation.clips[0].curves) == 7
    hinge = next(c for c in model.root.children if c.name == "hinge")
    assert len(hinge.children) == 1 and hinge.children[0].name == "wing"


def test_shared_assets_layout_deduplicates_textures(tmp_path: Path) -> None:
    p1 = KspPart(
        name="partOne",
        title="Part One",
        description="First",
        meshes=(MeshPart("body", Box(0.5, 0.5, 0.5), materials.BRUSHED_ALUMINUM),),
        colliders=(BoxColliderSpec("col", (0.0, 0.0, 0.0), (0.5, 0.5, 0.5)),),
        attach_nodes=(),
        dry_mass_kg=10.0,
        drag_cube_resolution=24,
    )
    p2 = KspPart(
        name="partTwo",
        title="Part Two",
        description="Second",
        meshes=(MeshPart("body", Cylinder(0.3, 0.5), materials.BRUSHED_ALUMINUM),),
        colliders=(BoxColliderSpec("col", (0.0, 0.0, 0.0), (0.6, 0.6, 0.5)),),
        attach_nodes=(),
        dry_mass_kg=15.0,
        drag_cube_resolution=24,
    )
    b1 = build_part(p1, tmp_path)
    b2 = build_part(p2, tmp_path)
    assert b1.cfg_path == tmp_path / "partOne.cfg"
    assert b2.cfg_path == tmp_path / "partTwo.cfg"
    assert "model = Nova/Parts/Assets/partOne" in b1.cfg_path.read_text()
    assert "model = Nova/Parts/Assets/partTwo" in b2.cfg_path.read_text()
    pngs = sorted(p.name for p in (tmp_path / "Assets").glob("*.png"))
    assert pngs == ["nova_brushed_aluminum.png", "nova_brushed_aluminum_NRM.png"]


def test_primitives_and_preview_renderer(tmp_path: Path) -> None:
    assert primitives.bulkhead_info(1.25) == (1, "size1")
    assert primitives.bulkhead_info(2.5) == (2, "size2")

    dome = primitives.tank_dome(0.625, 0.35, z_base=0.5, top=True)
    bolts = primitives.bolt_ring(0.55, 8, z_center=0.5)
    for shape in (dome, bolts):
        mesh = tessellate_shape(shape)
        _assert_outward_unity_winding(mesh.verts, mesh.normals, mesh.submeshes)

    part = KspPart(
        name="domeTest",
        title="Dome Preview",
        description="Preview test",
        meshes=(MeshPart("dome", dome, materials.WHITE_THERMAL),),
        colliders=(BoxColliderSpec("col", (0.0, 0.0, 0.675), (1.25, 1.25, 0.35)),),
        attach_nodes=(AttachNode("stack_bottom", (0.0, 0.0, 0.5), (0.0, 0.0, -1.0), size=1),),
        dry_mass_kg=40.0,
        drag_cube_resolution=24,
    )
    out_png = render_part_preview(part, tmp_path / "preview.png", panel_size=(200, 160))
    assert out_png.is_file()
    img = Image.open(out_png)
    assert img.size == (400, 320 + 44)
    # Verify non-blank rendered content
    arr = np.asarray(img)
    assert int(arr.max()) - int(arr.min()) > 80


def test_cli_incremental_cache(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    assert cli_main(["build", "novaTruss", "-o", str(tmp_path)]) == 0
    out1 = capsys.readouterr().out
    assert "Built novaTruss" in out1

    assert cli_main(["build", "novaTruss", "-o", str(tmp_path)]) == 0
    out2 = capsys.readouterr().out
    assert "Cached novaTruss" in out2

    assert cli_main(["build", "novaTruss", "-o", str(tmp_path), "--force"]) == 0
    out3 = capsys.readouterr().out
    assert "Built novaTruss" in out3
