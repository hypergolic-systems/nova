"""Fast pure-Python offscreen 3D preview renderer for ``KspPart`` review.

Produces a 2x2 engineering contact sheet (isometric front 3/4, isometric rear
3/4, front elevation, and collider + attach-node overlay) in ~1 second using
only numpy and Pillow — no GPU, X11 display, or KSP boot required.
"""

from __future__ import annotations

import math
from pathlib import Path
from typing import Iterable

import numpy as np
from PIL import Image, ImageDraw

from .mu import MuMesh
from .part import BoxColliderSpec, KspPart, MaterialSpec, MeshPart, TransformSpec
from .tessellate import cad_to_unity_dir, cad_to_unity_point, tessellate_shape
from .textures import TextureSpec


def _material_rgb(mat: MaterialSpec) -> tuple[float, float, float]:
    if isinstance(mat.texture, TextureSpec):
        r, g, b = mat.texture.base_rgb
        return (r / 255.0 * mat.color[0], g / 255.0 * mat.color[1], b / 255.0 * mat.color[2])
    return (mat.color[0] * 0.75, mat.color[1] * 0.75, mat.color[2] * 0.75)


def _collect_meshes(part: KspPart) -> list[tuple[MuMesh, tuple[float, float, float]]]:
    out: list[tuple[MuMesh, tuple[float, float, float]]] = []

    def add_mp(mp: MeshPart, offset: tuple[float, float, float]) -> None:
        m = tessellate_shape(
            mp.shape,
            linear_deflection=max(mp.linear_deflection, 0.003),
            angular_deflection=max(mp.angular_deflection, 0.30),
            scale=part.cad_scale,
        )
        if offset != (0.0, 0.0, 0.0):
            ox, oy, oz = offset
            m = MuMesh(
                verts=[(v[0] + ox, v[1] + oy, v[2] + oz) for v in m.verts],
                normals=m.normals,
                uvs=m.uvs,
                submeshes=m.submeshes,
            )
        out.append((m, _material_rgb(mp.material)))

    for mp in part.meshes:
        add_mp(mp, (0.0, 0.0, 0.0))

    def walk_tr(tr: TransformSpec, parent_off: tuple[float, float, float]) -> None:
        p = cad_to_unity_point(*tr.position_cad, scale=part.cad_scale)
        cur = (parent_off[0] + p[0], parent_off[1] + p[1], parent_off[2] + p[2])
        for mp in tr.meshes:
            add_mp(mp, cur)
        for ch in tr.children:
            walk_tr(ch, cur)

    for tr in part.transforms:
        walk_tr(tr, (0.0, 0.0, 0.0))

    return out


def _camera_basis(azim_deg: float, elev_deg: float) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """Orthographic camera basis ``(right, up, forward_to_camera)`` in Unity Y-up."""
    az = math.radians(azim_deg)
    el = math.radians(elev_deg)
    # Vector pointing from origin toward the camera
    fwd = np.array(
        [math.cos(el) * math.sin(az), math.sin(el), math.cos(el) * math.cos(az)],
        dtype=np.float64,
    )
    fwd /= np.linalg.norm(fwd)
    world_up = np.array([0.0, 1.0, 0.0], dtype=np.float64)
    if abs(float(np.dot(fwd, world_up))) > 0.99:
        world_up = np.array([0.0, 0.0, -1.0], dtype=np.float64)
    # Unity LH screen right = cross(world_up, fwd) or cross(fwd, world_up); choose right-handed image plane
    right = np.cross(world_up, fwd)
    right /= np.linalg.norm(right)
    up = np.cross(fwd, right)
    up /= np.linalg.norm(up)
    return right, up, fwd


def _render_view(
    meshes: list[tuple[MuMesh, tuple[float, float, float]]],
    center: np.ndarray,
    radius: float,
    width: int,
    height: int,
    azim_deg: float,
    elev_deg: float,
    *,
    bg_rgb: tuple[int, int, int] = (24, 30, 36),
    dim_factor: float = 1.0,
) -> tuple[Image.Image, tuple[np.ndarray, np.ndarray, np.ndarray, float]]:
    right, up, fwd = _camera_basis(azim_deg, elev_deg)
    # Key light from upper-front-right relative to camera, fill from left, subtle rim
    light_key = right * 0.45 + up * 0.65 + fwd * 0.60
    light_key /= np.linalg.norm(light_key)
    light_fill = -right * 0.65 + up * 0.25 + fwd * 0.50
    light_fill /= np.linalg.norm(light_fill)

    half_span = max(radius * 1.18, 0.1)
    scale = min(width, height) * 0.5 / half_span
    cx_img = width * 0.5
    cy_img = height * 0.5

    zbuf = np.full((height, width), -np.inf, dtype=np.float64)
    fb = np.empty((height, width, 3), dtype=np.uint8)
    fb[:, :, 0] = bg_rgb[0]
    fb[:, :, 1] = bg_rgb[1]
    fb[:, :, 2] = bg_rgb[2]

    for mesh, albedo in meshes:
        if not mesh.verts or not mesh.submeshes:
            continue
        verts = np.asarray(mesh.verts, dtype=np.float64) - center
        norms = np.asarray(mesh.normals, dtype=np.float64)
        tris = np.vstack([np.asarray(s, dtype=np.int64).reshape(-1, 3) for s in mesh.submeshes if s])

        v0 = verts[tris[:, 0]]
        v1 = verts[tris[:, 1]]
        v2 = verts[tris[:, 2]]
        # Face normal for flat-lit shading + backface cull
        fn = np.cross(v1 - v0, v2 - v0)
        fn_len = np.linalg.norm(fn, axis=1, keepdims=True)
        valid = fn_len[:, 0] > 1e-12
        v0, v1, v2 = v0[valid], v1[valid], v2[valid]
        t_valid = tris[valid]
        fn = fn[valid] / fn_len[valid]

        # Backface cull (only triangles facing camera)
        facing = (fn @ fwd) > -0.05
        if not np.any(facing):
            continue
        v0, v1, v2 = v0[facing], v1[facing], v2[facing]
        t_valid = t_valid[facing]
        # Smooth triangle shading normal = average of vertex normals
        n_avg = norms[t_valid[:, 0]] + norms[t_valid[:, 1]] + norms[t_valid[:, 2]]
        n_len = np.linalg.norm(n_avg, axis=1, keepdims=True)
        n_avg = np.where(n_len > 1e-9, n_avg / np.maximum(n_len, 1e-9), fn[facing])

        # Blinn-Phong lighting
        ndotk = np.clip(n_avg @ light_key, 0.0, 1.0)
        ndotf = np.clip(n_avg @ light_fill, 0.0, 1.0)
        half_vec = light_key + fwd
        half_vec /= np.linalg.norm(half_vec)
        spec = np.clip(n_avg @ half_vec, 0.0, 1.0) ** 24 * 0.35
        rim = (1.0 - np.clip(n_avg @ fwd, 0.0, 1.0)) ** 3 * 0.16

        lit = (0.20 + 0.72 * ndotk + 0.24 * ndotf)[:, None] * np.asarray(albedo)[None, :] + (spec + rim)[:, None]
        lit = np.clip(lit * dim_factor * 255.0, 0.0, 255.0).astype(np.uint8)

        # Project vertices to image pixel space
        x0 = (v0 @ right) * scale + cx_img
        y0 = cy_img - (v0 @ up) * scale
        z0 = v0 @ fwd

        x1 = (v1 @ right) * scale + cx_img
        y1 = cy_img - (v1 @ up) * scale
        z1 = v1 @ fwd

        x2 = (v2 @ right) * scale + cx_img
        y2 = cy_img - (v2 @ up) * scale
        z2 = v2 @ fwd

        min_x = np.maximum(np.floor(np.minimum(np.minimum(x0, x1), x2)).astype(np.int32), 0)
        max_x = np.minimum(np.ceil(np.maximum(np.maximum(x0, x1), x2)).astype(np.int32), width - 1)
        min_y = np.maximum(np.floor(np.minimum(np.minimum(y0, y1), y2)).astype(np.int32), 0)
        max_y = np.minimum(np.ceil(np.maximum(np.maximum(y0, y1), y2)).astype(np.int32), height - 1)

        denom = (y1 - y2) * (x0 - x2) + (x2 - x1) * (y0 - y2)

        for idx in range(len(lit)):
            d = denom[idx]
            if abs(d) < 1e-6:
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
            inside = (w0 >= -1e-4) & (w1 >= -1e-4) & (w2 >= -1e-4)
            if not np.any(inside):
                continue
            zval = w0 * z0[idx] + w1 * z1[idx] + w2 * z2[idx]
            sub_z = zbuf[iy0 : iy1 + 1, ix0 : ix1 + 1]
            closer = inside & (zval > sub_z)
            if np.any(closer):
                sub_z[closer] = zval[closer]
                fb[iy0 : iy1 + 1, ix0 : ix1 + 1][closer] = lit[idx]

    return Image.fromarray(fb, mode="RGB"), (right, up, fwd, scale)


def _project_pt(
    pt: np.ndarray,
    center: np.ndarray,
    right: np.ndarray,
    up: np.ndarray,
    scale: float,
    width: int,
    height: int,
) -> tuple[float, float]:
    rel = pt - center
    return (float(rel @ right) * scale + width * 0.5, height * 0.5 - float(rel @ up) * scale)


def _draw_overlay(
    img: Image.Image,
    part: KspPart,
    center: np.ndarray,
    right: np.ndarray,
    up: np.ndarray,
    scale: float,
) -> None:
    """Draw cyan collider wireframes and orange/green attach-node markers onto ``img``."""
    draw = ImageDraw.Draw(img)
    w, h = img.size

    # Box collider wireframes
    edges = (
        (0, 1), (1, 3), (3, 2), (2, 0),
        (4, 5), (5, 7), (7, 6), (6, 4),
        (0, 4), (1, 5), (2, 6), (3, 7),
    )
    for col in part.colliders:
        if not isinstance(col, BoxColliderSpec):
            continue
        c = np.asarray(cad_to_unity_point(*col.center_cad, scale=part.cad_scale), dtype=np.float64)
        sx, sy, sz = col.size_cad
        hs = np.array([abs(sx * part.cad_scale), abs(sz * part.cad_scale), abs(sy * part.cad_scale)]) * 0.5
        corners = [
            c + np.array([dx * hs[0], dy * hs[1], dz * hs[2]])
            for dx in (-1.0, 1.0)
            for dy in (-1.0, 1.0)
            for dz in (-1.0, 1.0)
        ]
        pts = [_project_pt(p, center, right, up, scale, w, h) for p in corners]
        for a, b in edges:
            draw.line([pts[a], pts[b]], fill=(72, 224, 212), width=2)

    # Attach nodes (position dot + outward direction arrow)
    for node in part.attach_nodes:
        p = np.asarray(cad_to_unity_point(*node.position_cad, scale=part.cad_scale), dtype=np.float64)
        d = np.asarray(cad_to_unity_dir(*node.direction_cad), dtype=np.float64)
        d_len = float(np.linalg.norm(d))
        if d_len > 1e-9:
            d = d / d_len
        p2 = p + d * 0.30
        x0, y0 = _project_pt(p, center, right, up, scale, w, h)
        x1, y1 = _project_pt(p2, center, right, up, scale, w, h)
        color = (255, 176, 56) if node.id == "attach" else (88, 240, 140)
        draw.line([(x0, y0), (x1, y1)], fill=color, width=3)
        r = 5
        draw.ellipse([(x0 - r, y0 - r), (x0 + r, y0 + r)], fill=color, outline=(16, 20, 24))
        draw.text((x1 + 4, y1 - 6), node.id, fill=color)


def render_part_preview(part: KspPart, out_path: str | Path, *, panel_size: tuple[int, int] = (560, 420)) -> Path:
    """Render a 2x2 shaded engineering preview sheet of ``part`` to ``out_path``."""
    meshes = _collect_meshes(part)
    all_v = np.vstack([np.asarray(m.verts, dtype=np.float64) for m, _ in meshes])
    lo = all_v.min(axis=0)
    hi = all_v.max(axis=0)
    center = 0.5 * (lo + hi)
    size = hi - lo
    radius = float(np.linalg.norm(size) * 0.5)

    pw, ph = panel_size
    header_h = 44
    sheet = Image.new("RGB", (pw * 2, ph * 2 + header_h), (16, 20, 25))
    draw = ImageDraw.Draw(sheet)

    n_tris = sum(sum(len(s) // 3 for s in m.submeshes) for m, _ in meshes)
    header = (
        f"{part.name}  -  {part.title}   |   "
        f"{size[0]:.3f} x {size[1]:.3f} x {size[2]:.3f} m   |   "
        f"{n_tris} tris   |   {len(part.colliders)} colliders   |   {part.dry_mass_kg:g} kg"
    )
    draw.text((16, 14), header, fill=(224, 232, 240))

    views = [
        ("ISOMETRIC 3/4", 35.0, 24.0, (0, header_h), False),
        ("REAR 3/4", 215.0, 28.0, (pw, header_h), False),
        ("FRONT ELEVATION (+Z)", 0.0, 0.0, (0, header_h + ph), False),
        ("COLLIDERS + ATTACH NODES", 35.0, 24.0, (pw, header_h + ph), True),
    ]

    for label, az, el, (ox, oy), overlay in views:
        panel, (right, up, _fwd, scale) = _render_view(
            meshes,
            center,
            radius,
            pw,
            ph,
            az,
            el,
            dim_factor=0.68 if overlay else 1.0,
        )
        if overlay:
            _draw_overlay(panel, part, center, right, up, scale)
        pdraw = ImageDraw.Draw(panel)
        pdraw.text((12, 10), label, fill=(160, 178, 194))
        pdraw.rectangle([(0, 0), (pw - 1, ph - 1)], outline=(42, 52, 62), width=1)
        sheet.paste(panel, (ox, oy))

    out = Path(out_path)
    out.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(out, format="PNG")
    return out
