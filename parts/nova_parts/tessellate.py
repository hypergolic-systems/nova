"""Tessellate build123d / OpenCascade B-Rep shapes into Unity-space ``MuMesh`` objects.

Coordinate conversion
---------------------
build123d uses a right-handed Z-up coordinate system (default unit: metres, or
scalable via ``scale``):
  - ``+X``: right
  - ``+Y``: forward / depth
  - ``+Z``: up (part stack axis)

KSP / Unity uses a left-handed Y-up coordinate system (metres):
  - ``+X``: right
  - ``+Y``: up (part stack axis)
  - ``+Z``: forward

We map ``(x, y, z)_cad -> (x, z, y)_unity`` (scaled by ``scale``). Because this
is an improper orthogonal reflection (det = -1), we swap each triangle's last
two indices ``(i0, i1, i2) -> (i0, i2, i1)`` so outward normals satisfy Unity's
clockwise left-handed winding convention ``dot(cross(v1 - v0, v2 - v0), n) > 0``.

UV projection modes
-------------------
  - ``"box"``: triplanar box projection in metres (``uv_scale`` = m per tile)
  - ``"cylindrical"``: seam-safe cylindrical wrap around Unity Y (CAD Z) on side
    faces (``u`` wraps around circumference, ``v`` along height) + planar caps
  - ``"planar"``: axis-aligned planar projection (normalized ``[0, 1]`` when
    ``uv_scale <= 0``, metric otherwise — ideal for solar wings and flag quads)
  - ``"ocp"``: OpenCascade's native parametric face ``(u, v)`` normalized to ``[0, 1]``
"""

from __future__ import annotations

import math
from typing import Iterable, Literal

import numpy as np
from build123d import Shape
from OCP.BRep import BRep_Tool
from OCP.BRepAdaptor import BRepAdaptor_Surface
from OCP.BRepLProp import BRepLProp_SLProps
from OCP.BRepMesh import BRepMesh_IncrementalMesh
from OCP.TopAbs import TopAbs_FACE, TopAbs_REVERSED
from OCP.TopExp import TopExp_Explorer
from OCP.TopLoc import TopLoc_Location
from OCP.TopoDS import TopoDS

from .mu import MuMesh, Vec2, Vec3, Vec4

UVProjection = Literal["box", "cylindrical", "planar", "ocp"]


def cad_to_unity_point(x: float, y: float, z: float, scale: float = 1.0) -> Vec3:
    """Convert a CAD right-handed Z-up point to Unity left-handed Y-up (metres)."""
    return (x * scale, z * scale, y * scale)


def cad_to_unity_dir(dx: float, dy: float, dz: float) -> Vec3:
    """Convert a CAD direction/normal vector to Unity left-handed Y-up."""
    return (dx, dz, dy)


def _normalize(v: tuple[float, float, float]) -> tuple[float, float, float]:
    length = math.sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
    if length < 1e-12:
        return (0.0, 1.0, 0.0)
    inv = 1.0 / length
    return (v[0] * inv, v[1] * inv, v[2] * inv)


def _box_uv(pos: Vec3, normal: Vec3, uv_scale: float) -> Vec2:
    """Triplanar / box UV projection in metres (``uv_scale`` = metres per UV tile)."""
    ax, ay, az = abs(normal[0]), abs(normal[1]), abs(normal[2])
    inv = 1.0 / uv_scale if uv_scale > 0 else 1.0
    if ay >= ax and ay >= az:
        return (pos[0] * inv, pos[2] * inv)
    if ax >= ay and ax >= az:
        return (pos[2] * inv, pos[1] * inv)
    return (pos[0] * inv, pos[1] * inv)


def compute_tangents(
    verts: list[Vec3],
    normals: list[Vec3],
    uvs: list[Vec2],
    indices: list[int],
) -> list[Vec4]:
    """Compute Lengyel per-vertex tangents ``(tx, ty, tz, handedness)`` for normal maps."""
    n_verts = len(verts)
    tan1 = np.zeros((n_verts, 3), dtype=np.float64)
    tan2 = np.zeros((n_verts, 3), dtype=np.float64)
    v_arr = np.asarray(verts, dtype=np.float64)
    uv_arr = np.asarray(uvs, dtype=np.float64)

    for k in range(0, len(indices), 3):
        i0, i1, i2 = indices[k], indices[k + 1], indices[k + 2]
        e1 = v_arr[i1] - v_arr[i0]
        e2 = v_arr[i2] - v_arr[i0]
        duv1 = uv_arr[i1] - uv_arr[i0]
        duv2 = uv_arr[i2] - uv_arr[i0]
        denom = duv1[0] * duv2[1] - duv2[0] * duv1[1]
        if abs(denom) < 1e-12:
            continue
        r = 1.0 / denom
        sdir = (duv2[1] * e1 - duv1[1] * e2) * r
        tdir = (duv1[0] * e2 - duv2[0] * e1) * r
        tan1[i0] += sdir
        tan1[i1] += sdir
        tan1[i2] += sdir
        tan2[i0] += tdir
        tan2[i1] += tdir
        tan2[i2] += tdir

    out: list[Vec4] = []
    n_arr = np.asarray(normals, dtype=np.float64)
    for i in range(n_verts):
        n = n_arr[i]
        t = tan1[i]
        ortho = t - n * float(np.dot(n, t))
        norm = float(np.linalg.norm(ortho))
        if norm < 1e-12:
            ref = np.array([1.0, 0.0, 0.0]) if abs(n[0]) < 0.9 else np.array([0.0, 0.0, 1.0])
            ortho = np.cross(n, ref)
            norm = float(np.linalg.norm(ortho))
        ortho = ortho / max(norm, 1e-12)
        w = -1.0 if float(np.dot(np.cross(n, ortho), tan2[i])) < 0.0 else 1.0
        out.append((float(ortho[0]), float(ortho[1]), float(ortho[2]), w))
    return out


def tessellate_shape(
    shape: Shape,
    *,
    linear_deflection: float = 0.002,
    angular_deflection: float = 0.25,
    scale: float = 1.0,
    uv_scale: float = 1.0,
    uv_projection: UVProjection = "box",
    uv_cylindrical_tiles: float = 1.0,
    include_tangents: bool = False,
) -> MuMesh:
    """Tessellate a build123d ``Shape`` into a Unity-space ``MuMesh``.

    Vertices are emitted per B-Rep face so hard edges stay crisp while curved
    surfaces (cylinders, fillets, cones) receive analytical smooth normals from
    OpenCascade.
    """
    # Pre-compute global Unity bounds BEFORE meshing (bounding_box() may clean cached meshes)
    bb = shape.bounding_box()
    u_min_x, u_min_y, u_min_z = cad_to_unity_point(bb.min.X, bb.min.Y, bb.min.Z, scale)
    u_max_x, u_max_y, u_max_z = cad_to_unity_point(bb.max.X, bb.max.Y, bb.max.Z, scale)
    y_span = max(u_max_y - u_min_y, 1e-6)
    x_span = max(u_max_x - u_min_x, 1e-6)
    z_span = max(u_max_z - u_min_z, 1e-6)
    cx_axis = 0.5 * (u_min_x + u_max_x)
    cz_axis = 0.5 * (u_min_z + u_max_z)

    wrapped = shape.wrapped
    BRepMesh_IncrementalMesh(wrapped, linear_deflection, False, angular_deflection, True)

    verts: list[Vec3] = []
    normals: list[Vec3] = []
    uvs: list[Vec2] = []
    indices: list[int] = []

    to_face = getattr(TopoDS, "Face_s", TopoDS.Face)
    explorer = TopExp_Explorer(wrapped, TopAbs_FACE)
    while explorer.More():
        face = to_face(explorer.Current())
        loc = TopLoc_Location()
        triangulation = BRep_Tool.Triangulation_s(face, loc)
        if triangulation is None:
            explorer.Next()
            continue

        trsf = loc.Transformation()
        reversed_face = face.Orientation() == TopAbs_REVERSED
        neg_trsf = trsf.IsNegative()
        n_nodes = triangulation.NbNodes()
        n_tris = triangulation.NbTriangles()
        if n_nodes == 0 or n_tris == 0:
            explorer.Next()
            continue

        # BRepAdaptor_Surface(face, True) already includes `face.Location()`,
        # so `slprops.Normal()` is already in world/shape space.
        surf = BRepAdaptor_Surface(face, True)
        slprops = BRepLProp_SLProps(surf, 1, 1e-7)
        has_uv = triangulation.HasUVNodes()

        face_verts_u: list[Vec3] = []
        face_normals_u: list[Vec3 | None] = []
        face_ocp_uvs: list[Vec2] = []

        for i in range(1, n_nodes + 1):
            p = triangulation.Node(i).Transformed(trsf)
            pu = cad_to_unity_point(p.X(), p.Y(), p.Z(), scale)
            face_verts_u.append(pu)

            nu: Vec3 | None = None
            if has_uv:
                uv_pt = triangulation.UVNode(i)
                face_ocp_uvs.append((float(uv_pt.X()), float(uv_pt.Y())))
                slprops.SetParameters(uv_pt.X(), uv_pt.Y())
                if slprops.IsNormalDefined():
                    d = slprops.Normal()
                    nx, ny, nz = d.X(), d.Y(), d.Z()
                    if reversed_face ^ neg_trsf:
                        nx, ny, nz = -nx, -ny, -nz
                    nu = _normalize(cad_to_unity_dir(nx, ny, nz))
            else:
                face_ocp_uvs.append((0.0, 0.0))
            face_normals_u.append(nu)

        tri_norm_accum = [[0.0, 0.0, 0.0] for _ in range(n_nodes)]
        face_tris: list[tuple[int, int, int]] = []

        for t in range(1, n_tris + 1):
            tri = triangulation.Triangle(t)
            a, b, c = tri.Get()
            i0, i1, i2 = a - 1, b - 1, c - 1
            if reversed_face ^ neg_trsf:
                i1, i2 = i2, i1
            # Reflection CAD (RH) -> Unity (LH) flips winding: swap last two
            i1, i2 = i2, i1

            v0, v1, v2 = face_verts_u[i0], face_verts_u[i1], face_verts_u[i2]
            e1 = (v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2])
            e2 = (v2[0] - v0[0], v2[1] - v0[1], v2[2] - v0[2])
            cx = e1[1] * e2[2] - e1[2] * e2[1]
            cy = e1[2] * e2[0] - e1[0] * e2[2]
            cz = e1[0] * e2[1] - e1[1] * e2[0]
            if cx * cx + cy * cy + cz * cz < 1e-24:
                continue

            face_tris.append((i0, i1, i2))
            for idx in (i0, i1, i2):
                tri_norm_accum[idx][0] += cx
                tri_norm_accum[idx][1] += cy
                tri_norm_accum[idx][2] += cz

        if not face_tris:
            explorer.Next()
            continue

        sum_n = [0.0, 0.0, 0.0]
        resolved_normals: list[Vec3] = []
        for idx in range(n_nodes):
            nu = face_normals_u[idx]
            if nu is None:
                acc = tri_norm_accum[idx]
                nu = _normalize((acc[0], acc[1], acc[2]))
            resolved_normals.append(nu)
            sum_n[0] += nu[0]
            sum_n[1] += nu[1]
            sum_n[2] += nu[2]

        face_avg_n = _normalize((sum_n[0], sum_n[1], sum_n[2]))

        # Compute per-vertex UVs according to uv_projection
        face_uvs: list[Vec2] = []
        is_cyl_side = uv_projection == "cylindrical" and abs(face_avg_n[1]) <= 0.72
        if is_cyl_side:
            for v in face_verts_u:
                theta = math.atan2(v[2] - cz_axis, v[0] - cx_axis)  # [-pi, pi]
                u = ((theta / (2.0 * math.pi)) % 1.0) * uv_cylindrical_tiles
                vv = (v[1] - u_min_y) / (uv_scale if uv_scale > 0 else y_span)
                face_uvs.append((u, vv))
        elif uv_projection == "planar":
            ax, ay, az = abs(face_avg_n[0]), abs(face_avg_n[1]), abs(face_avg_n[2])
            for v in face_verts_u:
                if ay >= ax and ay >= az:
                    u = (v[0] - u_min_x) / (uv_scale if uv_scale > 0 else x_span)
                    vv = (v[2] - u_min_z) / (uv_scale if uv_scale > 0 else z_span)
                elif ax >= ay and ax >= az:
                    u = (v[2] - u_min_z) / (uv_scale if uv_scale > 0 else z_span)
                    vv = (v[1] - u_min_y) / (uv_scale if uv_scale > 0 else y_span)
                else:
                    u = (v[0] - u_min_x) / (uv_scale if uv_scale > 0 else x_span)
                    vv = (v[1] - u_min_y) / (uv_scale if uv_scale > 0 else y_span)
                face_uvs.append((u, vv))
        elif uv_projection == "ocp" and has_uv:
            us = [p[0] for p in face_ocp_uvs]
            vs = [p[1] for p in face_ocp_uvs]
            umin, umax = min(us), max(us)
            vmin, vmax = min(vs), max(vs)
            uspan = max(umax - umin, 1e-6)
            vspan = max(vmax - vmin, 1e-6)
            tile = 1.0 / uv_scale if uv_scale > 0 else 1.0
            for pu_o, pv_o in face_ocp_uvs:
                face_uvs.append(((pu_o - umin) / uspan * tile, (pv_o - vmin) / vspan * tile))
        else:
            # Default: triplanar box projection (also used for cylindrical cap faces)
            for v in face_verts_u:
                face_uvs.append(_box_uv(v, face_avg_n, uv_scale))

        base_idx = len(verts)
        verts.extend(face_verts_u)
        normals.extend(resolved_normals)
        uvs.extend(face_uvs)

        # Seam-safe fixup for cylindrical projection: duplicate wrapped vertices
        # when a triangle crosses the u=0 / u=tiles branch cut.
        if is_cyl_side:
            half_tile = 0.5 * uv_cylindrical_tiles
            wrapped_cache: dict[int, int] = {}

            def wrap_vert(local_i: int) -> int:
                if local_i in wrapped_cache:
                    return wrapped_cache[local_i]
                new_idx = len(verts)
                verts.append(face_verts_u[local_i])
                normals.append(resolved_normals[local_i])
                ou, ov = face_uvs[local_i]
                uvs.append((ou + uv_cylindrical_tiles, ov))
                wrapped_cache[local_i] = new_idx
                return new_idx

            for i0, i1, i2 in face_tris:
                u0, u1, u2 = face_uvs[i0][0], face_uvs[i1][0], face_uvs[i2][0]
                umax_t = max(u0, u1, u2)
                umin_t = min(u0, u1, u2)
                if umax_t - umin_t > half_tile:
                    g0 = wrap_vert(i0) if u0 < umax_t - half_tile else base_idx + i0
                    g1 = wrap_vert(i1) if u1 < umax_t - half_tile else base_idx + i1
                    g2 = wrap_vert(i2) if u2 < umax_t - half_tile else base_idx + i2
                    indices.extend((g0, g1, g2))
                else:
                    indices.extend((base_idx + i0, base_idx + i1, base_idx + i2))
        else:
            for i0, i1, i2 in face_tris:
                indices.extend((base_idx + i0, base_idx + i1, base_idx + i2))

        explorer.Next()

    if not verts or not indices:
        raise ValueError("Tessellation produced an empty mesh")

    tangents = compute_tangents(verts, normals, uvs, indices) if include_tangents else []
    return MuMesh(
        verts=verts,
        normals=normals,
        uvs=uvs,
        tangents=tangents,
        submeshes=[indices],
    )


def merge_meshes(meshes: Iterable[MuMesh]) -> MuMesh:
    """Combine multiple ``MuMesh`` objects into a single mesh (same material)."""
    verts: list[Vec3] = []
    normals: list[Vec3] = []
    uvs: list[Vec2] = []
    tangents: list[Vec4] = []
    indices: list[int] = []

    mesh_list = list(meshes)
    has_tangents = all(bool(m.tangents) for m in mesh_list) and bool(mesh_list)

    for m in mesh_list:
        offset = len(verts)
        verts.extend(m.verts)
        normals.extend(m.normals)
        uvs.extend(m.uvs)
        if has_tangents:
            tangents.extend(m.tangents)
        for sub in m.submeshes:
            indices.extend(i + offset for i in sub)

    return MuMesh(
        verts=verts,
        normals=normals,
        uvs=uvs,
        tangents=tangents,
        submeshes=[indices] if indices else [],
    )


def mesh_bounds(meshes: Iterable[MuMesh]) -> tuple[Vec3, Vec3]:
    """Compute combined Unity-space ``(center, size)`` AABB over one or more meshes."""
    all_v = [v for m in meshes for v in m.verts]
    if not all_v:
        return ((0.0, 0.0, 0.0), (0.0, 0.0, 0.0))
    arr = np.asarray(all_v, dtype=np.float64)
    lo = arr.min(axis=0)
    hi = arr.max(axis=0)
    center = 0.5 * (lo + hi)
    size = hi - lo
    return (
        (float(center[0]), float(center[1]), float(center[2])),
        (float(size[0]), float(size[1]), float(size[2])),
    )
