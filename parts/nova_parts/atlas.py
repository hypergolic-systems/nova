"""Automatic non-overlapping UV atlas unwrapping powered by ``xatlas``.

Converts one or more tessellated ``MuMesh`` objects into a clean ``[0, 1]^2``
UV atlas with gutter padding, while returning the exact vertex mapping back to
the source mesh(es) so procedural bakers can sample per-material source UVs and
composite ambient occlusion / edge wear into a single texture set.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Sequence

import numpy as np
import xatlas

from .mu import MuMesh
from .tessellate import compute_tangents


@dataclass(frozen=True)
class AtlasResult:
    """Unwrapped single-mesh UV atlas plus mapping back to source vertices."""

    mesh: MuMesh
    # Index of the original vertex in the concatenated input meshes for each atlas vertex
    vmapping: np.ndarray
    # Source material index for each atlas vertex (length = len(mesh.verts))
    material_ids: np.ndarray
    # Original tileable source UV (box/cylindrical/planar) for each atlas vertex
    source_uvs: np.ndarray


def unwrap_atlas(
    meshes: Sequence[tuple[MuMesh, int]],
    *,
    resolution: int = 1024,
    padding: int = 4,
    include_tangents: bool = True,
) -> AtlasResult:
    """Unwrap one or more ``(MuMesh, material_id)`` pairs into one ``[0, 1]^2`` UV atlas."""
    if not meshes:
        raise ValueError("unwrap_atlas requires at least one mesh")

    v_chunks: list[np.ndarray] = []
    n_chunks: list[np.ndarray] = []
    uv_chunks: list[np.ndarray] = []
    m_chunks: list[np.ndarray] = []
    t_chunks: list[np.ndarray] = []

    offset = 0
    for mesh, mat_id in meshes:
        n_v = len(mesh.verts)
        if n_v == 0 or not mesh.submeshes:
            continue
        v_chunks.append(np.asarray(mesh.verts, dtype=np.float32))
        n_chunks.append(np.asarray(mesh.normals, dtype=np.float32))
        if mesh.uvs:
            uv_chunks.append(np.asarray(mesh.uvs, dtype=np.float32))
        else:
            uv_chunks.append(np.zeros((n_v, 2), dtype=np.float32))
        m_chunks.append(np.full(n_v, mat_id, dtype=np.int32))
        for sub in mesh.submeshes:
            if sub:
                t_chunks.append(np.asarray(sub, dtype=np.uint32).reshape(-1, 3) + offset)
        offset += n_v

    if not v_chunks or not t_chunks:
        raise ValueError("Input meshes contain no triangles")

    all_v = np.vstack(v_chunks)
    all_n = np.vstack(n_chunks)
    all_src_uv = np.vstack(uv_chunks)
    all_mat = np.concatenate(m_chunks)
    all_tris = np.vstack(t_chunks)

    atlas = xatlas.Atlas()
    atlas.add_mesh(all_v, all_tris, all_n)

    chart_opts = xatlas.ChartOptions()
    pack_opts = xatlas.PackOptions()
    pack_opts.resolution = int(resolution)
    pack_opts.padding = int(padding)
    pack_opts.bilinear = True
    pack_opts.blockAlign = True
    atlas.generate(chart_options=chart_opts, pack_options=pack_opts)

    vmapping, new_tris, new_uvs = atlas[0]
    vmapping = np.asarray(vmapping, dtype=np.int64)
    new_tris = np.asarray(new_tris, dtype=np.int64).reshape(-1)
    new_uvs = np.asarray(new_uvs, dtype=np.float64)

    # Normalize pixel coordinates to [0, 1]^2 (xatlas returns coords in [0, 1] or [0, res])
    if new_uvs.size > 0 and float(new_uvs.max()) > 1.5:
        w = max(int(atlas.width), 1)
        h = max(int(atlas.height), 1)
        new_uvs[:, 0] /= float(w)
        new_uvs[:, 1] /= float(h)

    remapped_v = all_v[vmapping]
    remapped_n = all_n[vmapping]
    remapped_src_uv = all_src_uv[vmapping]
    remapped_mat = all_mat[vmapping]

    verts_list = [(float(p[0]), float(p[1]), float(p[2])) for p in remapped_v]
    norms_list = [(float(n[0]), float(n[1]), float(n[2])) for n in remapped_n]
    uvs_list = [(float(u[0]), float(u[1])) for u in new_uvs]
    idx_list = [int(i) for i in new_tris]

    tangents = compute_tangents(verts_list, norms_list, uvs_list, idx_list) if include_tangents else []

    out_mesh = MuMesh(
        verts=verts_list,
        normals=norms_list,
        uvs=uvs_list,
        tangents=tangents,
        submeshes=[idx_list],
    )
    return AtlasResult(
        mesh=out_mesh,
        vmapping=vmapping,
        material_ids=remapped_mat,
        source_uvs=remapped_src_uv,
    )
