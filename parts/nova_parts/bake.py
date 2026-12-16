"""Procedural geometry baker: hemisphere ambient occlusion, edge wear, and material compositing.

Runs completely in Python + numpy + Pillow (no GPU/Blender):
  1. Multi-view Fibonacci-sphere orthographic depth-map ambient occlusion
     computes true full-geometry self-shadowing in crevices and under overhangs.
  2. Shared-position dihedral curvature detects sharp convex edges (metallic
     edge wear) and concave interior seams (crevice darkening).
  3. Rasterizes the ``xatlas`` UV atlas, sampling each source material's
     procedural albedo/gloss/normal textures via its original metric/cylindrical
     UVs, multiplying baked AO + crevice darkening, blending convex edge wear,
     and applying gutter edge dilation so mipmaps never bleed across chart seams.
"""

from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Sequence

import numpy as np
from PIL import Image

from .atlas import AtlasResult


@dataclass(frozen=True)
class BakeSpec:
    """Configuration for automatic UV-atlas unwrapping and geometry baking."""

    resolution: int = 1024
    padding: int = 4
    ao_samples: int = 26  # Fibonacci sphere shadow-map directions
    ao_map_res: int = 128  # resolution of each directional depth map
    ao_strength: float = 0.45  # 0 = no AO, 1 = pitch black full occlusion
    edge_wear: float = 0.16  # metallic brighten along sharp convex edges
    crevice_strength: float = 0.22  # subtle darkening in sharp concave seams
    dilation_px: int = 6  # gutter bleed radius


@dataclass(frozen=True)
class SourceMaterialImages:
    """Loaded source RGBA albedo+gloss and optional RGB normal map for baking."""

    albedo_rgba: np.ndarray  # (H, W, 4) float32 in [0, 1]
    normal_rgb: np.ndarray | None  # (H, W, 3) float32 in [0, 1] (or None -> flat normal)


@dataclass(frozen=True)
class BakedMaps:
    """Baked atlas albedo+gloss and normal map images."""

    albedo: Image.Image  # RGBA
    normal: Image.Image  # RGB tangent-space normal map


def _fibonacci_sphere(n: int) -> np.ndarray:
    """Deterministic unit vectors distributed evenly over the unit sphere."""
    golden_angle = math.pi * (3.0 - math.sqrt(5.0))
    dirs = np.empty((n, 3), dtype=np.float64)
    for i in range(n):
        y = 1.0 - (2.0 * (i + 0.5) / n)
        r = math.sqrt(max(0.0, 1.0 - y * y))
        theta = golden_angle * i
        dirs[i] = (math.cos(theta) * r, y, math.sin(theta) * r)
    return dirs


def _ortho_basis(fwd: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    ref = np.array([0.0, 1.0, 0.0]) if abs(float(fwd[1])) < 0.9 else np.array([1.0, 0.0, 0.0])
    right = np.cross(ref, fwd)
    right /= np.linalg.norm(right)
    up = np.cross(fwd, right)
    up /= np.linalg.norm(up)
    return right, up


def compute_vertex_ao(
    verts: np.ndarray,
    normals: np.ndarray,
    tris: np.ndarray,
    *,
    n_dirs: int = 26,
    map_res: int = 128,
) -> np.ndarray:
    """Compute per-vertex ambient occlusion in ``[0, 1]`` via directional depth maps."""
    lo = verts.min(axis=0)
    hi = verts.max(axis=0)
    center = 0.5 * (lo + hi)
    rel_v = verts - center
    radius = max(float(np.linalg.norm(rel_v, axis=1).max()), 1e-4) * 1.04
    bias = radius * 0.015  # self-shadowing epsilon

    v0 = rel_v[tris[:, 0]]
    v1 = rel_v[tris[:, 1]]
    v2 = rel_v[tris[:, 2]]

    dirs = _fibonacci_sphere(n_dirs)
    vis_accum = np.zeros(len(verts), dtype=np.float64)
    weight_accum = np.zeros(len(verts), dtype=np.float64)

    scale = map_res / (2.0 * radius)
    half_res = map_res * 0.5

    for d in dirs:
        ndotd = normals @ d
        active_verts = ndotd > 0.05
        if not np.any(active_verts):
            continue

        right, up = _ortho_basis(d)

        # Project all triangles into the orthographic shadow map (d points toward light)
        x0 = (v0 @ right) * scale + half_res
        y0 = (v0 @ up) * scale + half_res
        z0 = v0 @ d  # higher z = closer to light

        x1 = (v1 @ right) * scale + half_res
        y1 = (v1 @ up) * scale + half_res
        z1 = v1 @ d

        x2 = (v2 @ right) * scale + half_res
        y2 = (v2 @ up) * scale + half_res
        z2 = v2 @ d

        zbuf = np.full((map_res, map_res), -np.inf, dtype=np.float64)
        min_x = np.maximum(np.floor(np.minimum(np.minimum(x0, x1), x2)).astype(np.int32), 0)
        max_x = np.minimum(np.ceil(np.maximum(np.maximum(x0, x1), x2)).astype(np.int32), map_res - 1)
        min_y = np.maximum(np.floor(np.minimum(np.minimum(y0, y1), y2)).astype(np.int32), 0)
        max_y = np.minimum(np.ceil(np.maximum(np.maximum(y0, y1), y2)).astype(np.int32), map_res - 1)
        denom = (y1 - y2) * (x0 - x2) + (x2 - x1) * (y0 - y2)

        for idx in range(len(tris)):
            den = denom[idx]
            if abs(den) < 1e-6:
                continue
            ix0, ix1 = int(min_x[idx]), int(max_x[idx])
            iy0, iy1 = int(min_y[idx]), int(max_y[idx])
            if ix0 > ix1 or iy0 > iy1:
                continue
            xs = np.arange(ix0, ix1 + 1, dtype=np.float64) + 0.5
            ys = np.arange(iy0, iy1 + 1, dtype=np.float64) + 0.5
            gx, gy = np.meshgrid(xs, ys)
            inv_d = 1.0 / den
            w0 = ((y1[idx] - y2[idx]) * (gx - x2[idx]) + (x2[idx] - x1[idx]) * (gy - y2[idx])) * inv_d
            w1 = ((y2[idx] - y0[idx]) * (gx - x2[idx]) + (x0[idx] - x2[idx]) * (gy - y2[idx])) * inv_d
            w2 = 1.0 - w0 - w1
            inside = (w0 >= -1e-4) & (w1 >= -1e-4) & (w2 >= -1e-4)
            if not np.any(inside):
                continue
            zval = w0 * z0[idx] + w1 * z1[idx] + w2 * z2[idx]
            sub = zbuf[iy0 : iy1 + 1, ix0 : ix1 + 1]
            closer = inside & (zval > sub)
            if np.any(closer):
                sub[closer] = zval[closer]

        # Test active vertices against the depth map (offset slightly along normal)
        p_test = rel_v[active_verts] + normals[active_verts] * bias
        vx = np.clip(((p_test @ right) * scale + half_res).astype(np.int32), 0, map_res - 1)
        vy = np.clip(((p_test @ up) * scale + half_res).astype(np.int32), 0, map_res - 1)
        vz = p_test @ d

        # Visible if at or in front of the shadow map surface
        visible = (vz + bias * 0.5) >= zbuf[vy, vx]
        w = ndotd[active_verts]
        vis_accum[active_verts] += np.where(visible, w, 0.0)
        weight_accum[active_verts] += w

    return np.where(weight_accum > 1e-9, vis_accum / np.maximum(weight_accum, 1e-9), 1.0)


def compute_vertex_curvature(verts: np.ndarray, normals: np.ndarray, tris: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """Estimate per-vertex ``(convex_edge, concave_crevice)`` masks in ``[0, 1]``.

    Detects sharp seams between adjacent B-Rep faces by grouping vertices that
    share the same spatial position (within 0.5 mm) and comparing face normals
    against neighboring triangle centroids.
    """
    n_v = len(verts)
    # Compute average triangle centroid adjacent to each vertex
    tri_centroids = (verts[tris[:, 0]] + verts[tris[:, 1]] + verts[tris[:, 2]]) / 3.0
    c_accum = np.zeros((n_v, 3), dtype=np.float64)
    c_count = np.zeros(n_v, dtype=np.float64)
    for k in range(3):
        np.add.at(c_accum, tris[:, k], tri_centroids)
        np.add.at(c_count, tris[:, k], 1.0)
    v_centroid = c_accum / np.maximum(c_count[:, None], 1.0)

    # Group spatially coincident vertices (different B-Rep faces meet at sharp edges)
    keys = np.round(verts * 2000.0).astype(np.int64)  # 0.5 mm spatial buckets
    buckets: dict[tuple[int, int, int], list[int]] = {}
    for idx in range(n_v):
        k = (int(keys[idx, 0]), int(keys[idx, 1]), int(keys[idx, 2]))
        buckets.setdefault(k, []).append(idx)

    convex = np.zeros(n_v, dtype=np.float64)
    concave = np.zeros(n_v, dtype=np.float64)

    for grp in buckets.values():
        if len(grp) < 2:
            continue
        g_idx = np.asarray(grp, dtype=np.int64)
        g_norms = normals[g_idx]
        avg_n = g_norms.mean(axis=0)
        avg_len = float(np.linalg.norm(avg_n))
        if avg_len > 1e-6:
            avg_n = avg_n / avg_len
        # Normal spread measures sharpness of the seam (0 = smooth, 1 = 90 deg)
        dots = np.clip(g_norms @ avg_n, -1.0, 1.0)
        sharpness = float(np.clip(1.0 - dots.min(), 0.0, 1.0))
        if sharpness < 0.08:
            continue

        # Signed convexity: do adjacent face centroids sit behind or in front of avg_n?
        mean_c = v_centroid[g_idx].mean(axis=0)
        mean_p = verts[g_idx].mean(axis=0)
        to_c = mean_c - mean_p
        to_c_len = float(np.linalg.norm(to_c))
        if to_c_len < 1e-7:
            continue
        sign = float(np.dot(to_c / to_c_len, avg_n))
        # Centroids behind normal => convex corner (edge wear); in front => concave crease
        if sign < -0.02:
            convex[g_idx] = min(1.0, sharpness * 2.2)
        elif sign > 0.02:
            concave[g_idx] = min(1.0, sharpness * 2.2)

    return convex, concave


def _dilate_gutters(img: np.ndarray, mask: np.ndarray, radius: int) -> np.ndarray:
    """Bleed rendered chart boundary pixels into empty atlas gutters (prevents mipmap seams)."""
    out = img.copy()
    filled = mask.copy()
    for _ in range(radius):
        # 4-connected neighbor average into unfilled pixels
        empty = ~filled
        if not np.any(empty):
            break
        acc = np.zeros_like(out)
        cnt = np.zeros(filled.shape, dtype=np.float32)
        for dy, dx in ((-1, 0), (1, 0), (0, -1), (0, 1)):
            f_shift = np.roll(np.roll(filled, dy, axis=0), dx, axis=1)
            v_shift = np.roll(np.roll(out, dy, axis=0), dx, axis=1)
            use = empty & f_shift
            acc[use] += v_shift[use]
            cnt[use] += 1.0
        newly = empty & (cnt > 0)
        if not np.any(newly):
            break
        out[newly] = acc[newly] / cnt[newly, None]
        filled[newly] = True
    return out


def _sample_tiled(tex: np.ndarray, u: np.ndarray, v: np.ndarray) -> np.ndarray:
    """Nearest-bilinear tiled sample of a ``(H, W, C)`` texture in ``[0, 1]``."""
    h, w = tex.shape[0], tex.shape[1]
    px = np.floor((u % 1.0) * w).astype(np.int32) % w
    # Image row 0 is top (V=1), row H-1 is bottom (V=0)
    py = np.floor(((1.0 - (v % 1.0)) % 1.0) * h).astype(np.int32) % h
    return tex[py, px]


def bake_atlas_maps(
    atlas: AtlasResult,
    source_materials: Sequence[SourceMaterialImages],
    spec: BakeSpec,
) -> BakedMaps:
    """Bake unified albedo+gloss and normal map images for ``atlas``."""
    res = int(spec.resolution)
    verts = np.asarray(atlas.mesh.verts, dtype=np.float64)
    normals = np.asarray(atlas.mesh.normals, dtype=np.float64)
    uvs = np.asarray(atlas.mesh.uvs, dtype=np.float64)
    tris = np.asarray(atlas.mesh.submeshes[0], dtype=np.int64).reshape(-1, 3)

    # 1. Geometry signals: hemisphere AO + sharp convex/concave edge masks
    ao = compute_vertex_ao(verts, normals, tris, n_dirs=spec.ao_samples, map_res=spec.ao_map_res)
    convex, concave = compute_vertex_curvature(verts, normals, tris)

    # 2. Rasterize every atlas triangle into (res, res) buffers
    albedo_buf = np.zeros((res, res, 4), dtype=np.float32)
    normal_buf = np.zeros((res, res, 3), dtype=np.float32)
    normal_buf[:, :, 0] = 0.5
    normal_buf[:, :, 1] = 0.5
    normal_buf[:, :, 2] = 1.0
    filled = np.zeros((res, res), dtype=bool)

    # Atlas UV -> pixel coordinates (row 0 = top = V=1, row res-1 = bottom = V=0)
    ux = uvs[:, 0] * res
    uy = (1.0 - uvs[:, 1]) * res

    i0 = tris[:, 0]
    i1 = tris[:, 1]
    i2 = tris[:, 2]

    x0, y0 = ux[i0], uy[i0]
    x1, y1 = ux[i1], uy[i1]
    x2, y2 = ux[i2], uy[i2]

    min_x = np.maximum(np.floor(np.minimum(np.minimum(x0, x1), x2)).astype(np.int32), 0)
    max_x = np.minimum(np.ceil(np.maximum(np.maximum(x0, x1), x2)).astype(np.int32), res - 1)
    min_y = np.maximum(np.floor(np.minimum(np.minimum(y0, y1), y2)).astype(np.int32), 0)
    max_y = np.minimum(np.ceil(np.maximum(np.maximum(y0, y1), y2)).astype(np.int32), res - 1)
    denom = (y1 - y2) * (x0 - x2) + (x2 - x1) * (y0 - y2)

    src_u = atlas.source_uvs[:, 0]
    src_v = atlas.source_uvs[:, 1]
    mat_ids = atlas.material_ids

    for t in range(len(tris)):
        den = denom[t]
        if abs(den) < 1e-7:
            continue
        ix0, ix1 = int(min_x[t]), int(max_x[t])
        iy0, iy1 = int(min_y[t]), int(max_y[t])
        if ix0 > ix1 or iy0 > iy1:
            continue

        xs = np.arange(ix0, ix1 + 1, dtype=np.float64) + 0.5
        ys = np.arange(iy0, iy1 + 1, dtype=np.float64) + 0.5
        gx, gy = np.meshgrid(xs, ys)
        inv_d = 1.0 / den
        w0 = ((y1[t] - y2[t]) * (gx - x2[t]) + (x2[t] - x1[t]) * (gy - y2[t])) * inv_d
        w1 = ((y2[t] - y0[t]) * (gx - x2[t]) + (x0[t] - x2[t]) * (gy - y2[t])) * inv_d
        w2 = 1.0 - w0 - w1

        inside = (w0 >= -0.02) & (w1 >= -0.02) & (w2 >= -0.02)
        if not np.any(inside):
            continue

        # Clamp barycentrics to [0, 1] for crisp extrapolation at chart edges
        cw0 = np.clip(w0[inside], 0.0, 1.0)
        cw1 = np.clip(w1[inside], 0.0, 1.0)
        cw2 = np.clip(w2[inside], 0.0, 1.0)
        csum = np.maximum(cw0 + cw1 + cw2, 1e-9)
        cw0 /= csum
        cw1 /= csum
        cw2 /= csum

        a, b, c = int(i0[t]), int(i1[t]), int(i2[t])
        su = cw0 * src_u[a] + cw1 * src_u[b] + cw2 * src_u[c]
        sv = cw0 * src_v[a] + cw1 * src_v[b] + cw2 * src_v[c]
        p_ao = cw0 * ao[a] + cw1 * ao[b] + cw2 * ao[c]
        p_conv = cw0 * convex[a] + cw1 * convex[b] + cw2 * convex[c]
        p_conc = cw0 * concave[a] + cw1 * concave[b] + cw2 * concave[c]

        mat_img = source_materials[int(mat_ids[a])]
        sampled = _sample_tiled(mat_img.albedo_rgba, su, sv).astype(np.float32)

        # Apply AO + concave crevice darkening + convex metallic edge wear
        ao_factor = (1.0 - spec.ao_strength) + spec.ao_strength * p_ao.astype(np.float32)
        crev_factor = 1.0 - spec.crevice_strength * p_conc.astype(np.float32)
        shade = np.clip(ao_factor * crev_factor, 0.15, 1.0)

        wear = (spec.edge_wear * p_conv).astype(np.float32)
        # Brighten RGB slightly toward cool brushed metal along worn edges
        rgb = sampled[:, :3] * shade[:, None]
        rgb = rgb * (1.0 - wear[:, None]) + np.array([0.82, 0.85, 0.88], dtype=np.float32)[None, :] * wear[:, None]
        gloss = np.clip(sampled[:, 3] * (0.45 + 0.55 * shade) + wear * 0.45, 0.0, 1.0)

        sub_a = albedo_buf[iy0 : iy1 + 1, ix0 : ix1 + 1]
        sub_a[inside, :3] = np.clip(rgb, 0.0, 1.0)
        sub_a[inside, 3] = gloss

        if mat_img.normal_rgb is not None:
            sampled_n = _sample_tiled(mat_img.normal_rgb, su, sv).astype(np.float32)
            sub_n = normal_buf[iy0 : iy1 + 1, ix0 : ix1 + 1]
            sub_n[inside] = sampled_n

        filled[iy0 : iy1 + 1, ix0 : ix1 + 1][inside] = True

    # 3. Gutter dilation so mipmaps never pull black into chart borders
    albedo_buf = _dilate_gutters(albedo_buf, filled, spec.dilation_px)
    normal_buf = _dilate_gutters(normal_buf, filled, spec.dilation_px)

    albedo_u8 = np.clip(albedo_buf * 255.0, 0.0, 255.0).astype(np.uint8)
    normal_u8 = np.clip(normal_buf * 255.0, 0.0, 255.0).astype(np.uint8)
    return BakedMaps(
        albedo=Image.fromarray(albedo_u8, mode="RGBA"),
        normal=Image.fromarray(normal_u8, mode="RGB"),
    )
