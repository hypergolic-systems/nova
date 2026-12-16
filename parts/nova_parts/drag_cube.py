"""Compute KSP ``DRAG_CUBE`` entries directly from Unity-space meshes.

Headless KSP (``-batchmode -nographics``) cannot render drag cubes at boot for
parts that are absent from ``PartDatabase.cfg``. Providing an explicit
``DRAG_CUBE`` node in each generated ``PART`` ``.cfg`` solves both headless
boot and gives accurate aerodynamics in KSP without needing a GPU pass.

Each ``cube = Default, ...`` line carries 24 floats:
  - 6 faces in ``DragCube.DragFace`` order: ``XP, XN, YP, YN, ZP, ZN``
    each with ``(area, drag, depth)`` = 18 floats
  - bounding-box ``center = (cx, cy, cz)`` = 3 floats
  - bounding-box ``size = (sx, sy, sz)`` = 3 floats
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Iterable

import numpy as np

from .mu import MuMesh, Vec3


@dataclass(frozen=True)
class DragCube:
    faces: tuple[tuple[float, float, float], ...]  # 6x (area, drag, depth) for XP, XN, YP, YN, ZP, ZN
    center: Vec3
    size: Vec3

    def to_cfg_line(self, name: str = "Default") -> str:
        """Format as KSP's ``cube = Default, ...`` line."""
        parts = [name]
        for area, drag, depth in self.faces:
            parts.append(f"{area:.4g},{drag:.4g},{depth:.4g}")
        parts.append(f"{self.center[0]:.4g},{self.center[1]:.4g},{self.center[2]:.4g}")
        parts.append(f"{self.size[0]:.4g},{self.size[1]:.4g},{self.size[2]:.4g}")
        return f"cube = {', '.join(parts)}"


# 6 orthographic camera basis definitions in Unity space:
# (face_name, u_axis, v_axis, forward_dir_toward_face)
# Camera looks along -forward_dir (from +forward side toward part).
_FACES = (
    ("XP", (0, 0, 1), (0, 1, 0), (1, 0, 0)),
    ("XN", (0, 0, -1), (0, 1, 0), (-1, 0, 0)),
    ("YP", (1, 0, 0), (0, 0, 1), (0, 1, 0)),
    ("YN", (1, 0, 0), (0, 0, -1), (0, -1, 0)),
    ("ZP", (-1, 0, 0), (0, 1, 0), (0, 0, 1)),
    ("ZN", (1, 0, 0), (0, 1, 0), (0, 0, -1)),
)


def compute_drag_cube(meshes: Iterable[MuMesh], resolution: int = 96) -> DragCube:
    """Compute a KSP ``DragCube`` by orthographic rasterization of ``meshes``."""
    v_chunks: list[np.ndarray] = []
    t_chunks: list[np.ndarray] = []
    offset = 0
    for m in meshes:
        if not m.verts or not m.submeshes:
            continue
        v_chunks.append(np.asarray(m.verts, dtype=np.float64))
        for sub in m.submeshes:
            if sub:
                t_chunks.append(np.asarray(sub, dtype=np.int64).reshape(-1, 3) + offset)
        offset += len(m.verts)

    if not v_chunks or not t_chunks:
        raise ValueError("Cannot compute drag cube for empty mesh set")

    verts = np.vstack(v_chunks)
    tris = np.vstack(t_chunks)

    lo = verts.min(axis=0)
    hi = verts.max(axis=0)
    center = 0.5 * (lo + hi)
    size = np.maximum(hi - lo, 1e-4)

    # Precompute triangle vertices and unit geometric normals (Unity LH outward = cross(v1-v0, v2-v0))
    v0 = verts[tris[:, 0]]
    v1 = verts[tris[:, 1]]
    v2 = verts[tris[:, 2]]
    fn = np.cross(v1 - v0, v2 - v0)
    fn_len = np.linalg.norm(fn, axis=1, keepdims=True)
    valid = fn_len[:, 0] > 1e-12
    v0, v1, v2 = v0[valid], v1[valid], v2[valid]
    fn = fn[valid] / fn_len[valid]

    face_results: list[tuple[float, float, float]] = []

    for _name, u_ax, v_ax, f_ax in _FACES:
        u_vec = np.asarray(u_ax, dtype=np.float64)
        v_vec = np.asarray(v_ax, dtype=np.float64)
        f_vec = np.asarray(f_ax, dtype=np.float64)

        # Bounding box extents in camera (u, v, f) coordinates
        rel = verts - center
        u_all = rel @ u_vec
        v_all = rel @ v_vec
        f_all = rel @ f_vec

        u_min, u_max = float(u_all.min()), float(u_all.max())
        v_min, v_max = float(v_all.min()), float(v_all.max())
        f_min, f_max = float(f_all.min()), float(f_all.max())

        u_span = max(u_max - u_min, 1e-4)
        v_span = max(v_max - v_min, 1e-4)
        f_span = max(f_max - f_min, 1e-4)

        # Backface cull: only triangles facing the camera (+f_vec)
        ndotf = fn @ f_vec
        front = ndotf > 1e-4
        if not np.any(front):
            face_results.append((0.0, 0.0, 0.0))
            continue

        p0 = v0[front] - center
        p1 = v1[front] - center
        p2 = v2[front] - center
        nf = ndotf[front]

        # Project triangle vertices to pixel coordinates [0, resolution]
        x0 = (p0 @ u_vec - u_min) / u_span * resolution
        y0 = (p0 @ v_vec - v_min) / v_span * resolution
        z0 = f_max - (p0 @ f_vec)  # depth from front of bounding box (>= 0)

        x1 = (p1 @ u_vec - u_min) / u_span * resolution
        y1 = (p1 @ v_vec - v_min) / v_span * resolution
        z1 = f_max - (p1 @ f_vec)

        x2 = (p2 @ u_vec - u_min) / u_span * resolution
        y2 = (p2 @ v_vec - v_min) / v_span * resolution
        z2 = f_max - (p2 @ f_vec)

        zbuf = np.full((resolution, resolution), np.inf, dtype=np.float64)
        dbuf = np.zeros((resolution, resolution), dtype=np.float64)

        # Bounding box of each triangle in pixel indices
        min_x = np.maximum(np.floor(np.minimum(np.minimum(x0, x1), x2)).astype(np.int32), 0)
        max_x = np.minimum(np.ceil(np.maximum(np.maximum(x0, x1), x2)).astype(np.int32), resolution - 1)
        min_y = np.maximum(np.floor(np.minimum(np.minimum(y0, y1), y2)).astype(np.int32), 0)
        max_y = np.minimum(np.ceil(np.maximum(np.maximum(y0, y1), y2)).astype(np.int32), resolution - 1)

        # Edge function denominator (2x signed area in pixel space)
        denom = (y1 - y2) * (x0 - x2) + (x2 - x1) * (y0 - y2)

        for idx in range(len(nf)):
            d = denom[idx]
            if abs(d) < 1e-9:
                continue
            ix0, ix1 = int(min_x[idx]), int(max_x[idx])
            iy0, iy1 = int(min_y[idx]), int(max_y[idx])
            if ix0 > ix1 or iy0 > iy1:
                continue

            xs = np.arange(ix0, ix1 + 1, dtype=np.float64) + 0.5
            ys = np.arange(iy0, iy1 + 1, dtype=np.float64) + 0.5
            gx, gy = np.meshgrid(xs, ys)

            inv_d = 1.0 / d
            w0 = ((y1[idx] - y2[idx]) * (gx - x2[idx]) + (x2[idx] - x1[idx]) * (gy - y2[idx])) * inv_d
            w1 = ((y2[idx] - y0[idx]) * (gx - x2[idx]) + (x0[idx] - x2[idx]) * (gy - y2[idx])) * inv_d
            w2 = 1.0 - w0 - w1

            inside = (w0 >= -1e-6) & (w1 >= -1e-6) & (w2 >= -1e-6)
            if not np.any(inside):
                continue

            depth_val = w0 * z0[idx] + w1 * z1[idx] + w2 * z2[idx]
            sub_z = zbuf[iy0 : iy1 + 1, ix0 : ix1 + 1]
            closer = inside & (depth_val < sub_z)
            if np.any(closer):
                sub_z[closer] = depth_val[closer]
                # KSP's dragCurve approximates dot(n, view)^2 smoothly from 0..1
                dbuf[iy0 : iy1 + 1, ix0 : ix1 + 1][closer] = float(nf[idx] ** 2)

        hit = np.isfinite(zbuf)
        n_hit = int(np.count_nonzero(hit))
        if n_hit == 0:
            face_results.append((0.0, 0.0, 0.0))
            continue

        pixel_area = (u_span * v_span) / (resolution * resolution)
        area = n_hit * pixel_area
        drag = float(dbuf[hit].mean())
        # Use 95th-percentile visible depth to avoid grazing-edge outliers while
        # matching KSP's depth scale.
        depth = float(np.clip(np.percentile(zbuf[hit], 95), 0.0, f_span))
        face_results.append((area, drag, depth))

    return DragCube(
        faces=tuple(face_results),
        center=(float(center[0]), float(center[1]), float(center[2])),
        size=(float(size[0]), float(size[1]), float(size[2])),
    )
