"""Shared CAD primitives and KSP standard bulkhead constants (metres, Z-up).

All primitives are authored in build123d's right-handed Z-up coordinate system
so parts across Nova share consistent diameters, mounting flanges, chamfers,
and fastener proportions.
"""

from __future__ import annotations

import math
from typing import Sequence

from build123d import (
    Align,
    Axis,
    Box,
    Compound,
    Cylinder,
    GeomType,
    Location,
    Shape,
    Sphere,
    Vector,
    chamfer,
)

# Standard KSP bulkhead diameters (metres)
SIZE_0 = 0.625
SIZE_1 = 1.25
SIZE_1P5 = 1.875
SIZE_2 = 2.5
SIZE_3 = 3.75
SIZE_4 = 5.0

_BULKHEAD_TABLE: tuple[tuple[float, int, str], ...] = (
    (SIZE_0, 0, "size0"),
    (SIZE_1, 1, "size1"),
    (SIZE_1P5, 1, "size1p5"),
    (SIZE_2, 2, "size2"),
    (SIZE_3, 3, "size3"),
    (SIZE_4, 4, "size4"),
)


def bulkhead_info(diameter_m: float) -> tuple[int, str]:
    """Return ``(attach_node_size, bulkhead_profile)`` for the closest KSP standard diameter."""
    best = min(_BULKHEAD_TABLE, key=lambda row: abs(row[0] - diameter_m))
    return best[1], best[2]


def strut_between(p0: Vector | Sequence[float], p1: Vector | Sequence[float], radius: float) -> Shape:
    """Create a cylindrical structural tube connecting ``p0`` to ``p1``."""
    v0 = p0 if isinstance(p0, Vector) else Vector(*p0)
    v1 = p1 if isinstance(p1, Vector) else Vector(*p1)
    diff = v1 - v0
    length = diff.length
    if length < 1e-6:
        raise ValueError("Zero-length strut")
    mid = (v0 + v1) * 0.5
    direction = diff.normalized()

    z_axis = Vector(0, 0, 1)
    dot = max(-1.0, min(1.0, z_axis.dot(direction)))
    cyl = Cylinder(radius, length, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    if dot > 1.0 - 1e-6:
        return cyl.move(Location(mid))
    if dot < -1.0 + 1e-6:
        return cyl.rotate(Axis.X, 180.0).move(Location(mid))
    rot_axis = z_axis.cross(direction).normalized()
    angle_deg = math.degrees(math.acos(dot))
    return cyl.rotate(Axis((0, 0, 0), rot_axis), angle_deg).move(Location(mid))


def collar(radius: float, height: float, position: Sequence[float] = (0.0, 0.0, 0.0)) -> Shape:
    """Machined cylindrical node collar / sleeve centered at ``position``."""
    return Cylinder(radius, height, align=(Align.CENTER, Align.CENTER, Align.CENTER)).move(
        Location(tuple(position))
    )


def interface_ring(
    outer_d: float,
    inner_d: float,
    height: float,
    *,
    z_center: float = 0.0,
    chamfer_len: float = 0.008,
    n_gussets: int = 8,
    gusset_inward: float | None = None,
    gusset_width: float = 0.045,
) -> Compound:
    """Machined circular KSP bulkhead interface ring with chamfered outer rim.

    If ``gusset_inward`` is ``+1`` or ``-1`` (and ``n_gussets > 0``), adds radial
    stiffening gussets recessed on that side of the ring so they never protrude
    past the outer stack mating plane.
    """
    if inner_d >= outer_d:
        raise ValueError(f"inner_d ({inner_d}) must be < outer_d ({outer_d})")
    outer = Cylinder(outer_d * 0.5, height, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    inner = Cylinder(inner_d * 0.5, height + 0.01, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    ring = outer - inner

    c_len = min(chamfer_len, height * 0.25, (outer_d - inner_d) * 0.2)
    if c_len > 1e-5:
        outer_edges = [
            e
            for e in ring.edges()
            if e.geom_type == GeomType.CIRCLE and abs(e.radius - outer_d * 0.5) < 1e-3
        ]
        if outer_edges:
            ring = chamfer(outer_edges, length=c_len)

    parts: list[Shape] = [ring.move(Location((0.0, 0.0, z_center)))]

    if gusset_inward is not None and n_gussets > 0:
        sign = 1.0 if gusset_inward >= 0 else -1.0
        lug_r = 0.5 * (outer_d * 0.5 + inner_d * 0.5)
        lug_rad_w = (outer_d - inner_d) * 0.44
        gusset_h = height * 0.55
        gusset_z = z_center + sign * (height * 0.5 + gusset_h * 0.5 - 0.004)
        for i in range(n_gussets):
            angle = i * (360.0 / n_gussets) + (180.0 / n_gussets)
            rad = math.radians(angle)
            lx = lug_r * math.cos(rad)
            ly = lug_r * math.sin(rad)
            boss = Box(lug_rad_w, gusset_width, gusset_h, align=(Align.CENTER, Align.CENTER, Align.CENTER))
            parts.append(boss.rotate(Axis.Z, angle).move(Location((lx, ly, gusset_z))))

    return Compound(children=parts)


def bolt_ring(
    pitch_radius: float,
    count: int,
    *,
    bolt_radius: float = 0.012,
    bolt_height: float = 0.012,
    z_center: float = 0.0,
    angle_offset_deg: float = 0.0,
) -> Compound:
    """Circular pattern of cylindrical bolt heads / fasteners around the Z axis."""
    bolts: list[Shape] = []
    for i in range(count):
        ang = math.radians(angle_offset_deg + i * (360.0 / count))
        x = pitch_radius * math.cos(ang)
        y = pitch_radius * math.sin(ang)
        b = Cylinder(bolt_radius, bolt_height, align=(Align.CENTER, Align.CENTER, Align.CENTER))
        bolts.append(b.move(Location((x, y, z_center))))
    return Compound(children=bolts)


def tank_dome(radius: float, dome_height: float, *, z_base: float = 0.0, top: bool = True) -> Shape:
    """Ellipsoidal propellant tank bulkhead dome (hemisphere scaled to ``dome_height``)."""
    sph = Sphere(radius)
    # Cut to upper or lower hemisphere, then scale Z to dome_height / radius
    cut_box = Box(radius * 3.0, radius * 3.0, radius * 2.0, align=(Align.CENTER, Align.CENTER, Align.MIN))
    if not top:
        cut_box = cut_box.move(Location((0.0, 0.0, -radius * 2.0)))
    hemi = sph & cut_box
    z_scale = dome_height / radius
    if abs(z_scale - 1.0) > 1e-4:
        hemi = hemi.scale((1.0, 1.0, z_scale))
    return hemi.move(Location((0.0, 0.0, z_base)))


def panel_plate(width: float, length: float, thickness: float, *, bevel: float = 0.0) -> Shape:
    """Flat structural / solar / radiator plate centered at the origin."""
    plate = Box(width, length, thickness, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    if bevel > 1e-5:
        b = min(bevel, thickness * 0.35, width * 0.1, length * 0.1)
        plate = chamfer(plate.edges(), length=b)
    return plate


def flag_quad(
    width: float,
    height: float,
    *,
    position: Sequence[float] = (0.0, 0.0, 0.0),
    curve_radius: float | None = None,
    segments: int = 12,
) -> tuple[list[tuple[float, float, float]], list[tuple[float, float, float]], list[tuple[float, float]], list[int]]:
    """Generate a Unity-space mission flag quad (flat or wrapped around a cylinder).

    Returns ``(verts, normals, uvs, indices)`` in Unity Y-up coordinates facing
    ``+Z`` (flat) or radially outward around ``+Z`` (curved) with exact ``[0, 1]^2``
    UVs for KSP's ``FlagDecal`` module.
    """
    from .tessellate import cad_to_unity_point

    cx, cy, cz = cad_to_unity_point(position[0], position[1], position[2])
    verts: list[tuple[float, float, float]] = []
    normals: list[tuple[float, float, float]] = []
    uvs: list[tuple[float, float]] = []
    indices: list[int] = []

    cols = max(1, segments) if curve_radius is not None else 1
    for i in range(cols + 1):
        u = i / cols
        if curve_radius is not None:
            arc = width / curve_radius
            theta = (u - 0.5) * arc
            x = cx + curve_radius * math.sin(theta)
            z = cz + curve_radius * (math.cos(theta) - 1.0)
            nx, nz = math.sin(theta), math.cos(theta)
        else:
            x = cx + (u - 0.5) * width
            z = cz
            nx, nz = 0.0, 1.0

        # Bottom (v=0) and top (v=1) vertices
        verts.append((x, cy - height * 0.5, z))
        normals.append((nx, 0.0, nz))
        uvs.append((u, 0.0))

        verts.append((x, cy + height * 0.5, z))
        normals.append((nx, 0.0, nz))
        uvs.append((u, 1.0))

    for i in range(cols):
        b0 = i * 2
        t0 = b0 + 1
        b1 = b0 + 2
        t1 = b0 + 3
        # Unity LH clockwise outward winding facing +Z: cross(v1-v0, v2-v0) = +Z
        indices.extend((b0, t0, t1, b0, t1, b1))

    return verts, normals, uvs, indices
