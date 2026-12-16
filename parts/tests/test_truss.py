"""End-to-end tests for the demo structural truss part (`novaTruss`)."""

from __future__ import annotations

import re
import tomllib
from pathlib import Path

import numpy as np
import pytest

from defs.truss import make_structural_truss
from nova_parts import build_part, read_mu


def test_nova_truss_builds_cleanly(tmp_path: Path) -> None:
    spec = make_structural_truss()
    built = build_part(spec, tmp_path)

    assert built.mu_path.is_file()
    assert built.cfg_path.is_file()
    assert len(built.texture_paths) == 4  # 2 materials x (albedo + normal)
    assert built.bounds_center == pytest.approx((0.0, 0.0, 0.0), abs=1e-3)
    assert built.bounds_size == pytest.approx((1.25, 2.0, 1.25), abs=1e-3)

    # Verify .mu parses back cleanly with valid Unity outward winding
    model = read_mu(built.mu_path)
    assert model.name == "novaTruss"
    assert len(model.materials) == 2
    assert len(model.textures) == 4

    mesh_objs = [c for c in model.root.children if c.mesh is not None]
    col_objs = [c for c in model.root.children if c.colliders]
    assert len(mesh_objs) == 2
    assert len(col_objs) == 3

    for obj in mesh_objs:
        assert obj.mesh is not None
        assert obj.renderer is not None and len(obj.renderer.materials) == 1
        v = np.asarray(obj.mesh.verts, dtype=np.float64)
        n = np.asarray(obj.mesh.normals, dtype=np.float64)
        for sub in obj.mesh.submeshes:
            tris = np.asarray(sub, dtype=np.int64).reshape(-1, 3)
            cross = np.cross(v[tris[:, 1]] - v[tris[:, 0]], v[tris[:, 2]] - v[tris[:, 0]])
            navg = n[tris[:, 0]] + n[tris[:, 1]] + n[tris[:, 2]]
            assert np.all(np.einsum("ij,ij->i", cross, navg) > 0.0)

    # Verify .cfg uses shared Assets/ MODEL node, flush attach nodes, and well-formed DRAG_CUBE
    cfg = built.cfg_path.read_text(encoding="utf-8")
    assert "name = novaTruss" in cfg
    assert "model = Nova/Parts/Assets/novaTruss" in cfg
    assert "node_stack_top = 0, 1, 0, 0, 1, 0, 1" in cfg
    assert "node_stack_bottom = 0, -1, 0, 0, -1, 0, 1" in cfg
    m = re.search(r"cube = Default, (.+)", cfg)
    assert m is not None
    nums = [float(tok.strip()) for tok in m.group(1).split(",")]
    assert len(nums) == 24
    assert all(np.isfinite(nums))


def test_nova_truss_matches_hand_owned_definition() -> None:
    repo_root = Path(__file__).resolve().parents[2]
    def_path = repo_root / "data/Parts/Nova/novaTruss.toml"
    assert def_path.is_file(), f"Missing Nova part definition at {def_path}"
    data = tomllib.loads(def_path.read_text(encoding="utf-8"))
    spec = make_structural_truss()
    assert data["part"] == spec.name
    assert data["dry_mass_kg"] == pytest.approx(spec.dry_mass_kg)
