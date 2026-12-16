"""Invariant tests for tessellation, drag cubes, textures, and deterministic builds."""

from __future__ import annotations

from pathlib import Path

import numpy as np
import pytest
from build123d import Align, Axis, Box, Cylinder, chamfer

from nova_parts import (
    AttachNode,
    BoxColliderSpec,
    KspPart,
    MaterialSpec,
    MeshPart,
    TextureSpec,
    build_part,
    compute_drag_cube,
    tessellate_shape,
)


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
