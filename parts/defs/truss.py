"""Parametric structural spaceframe truss built with build123d.

Demo part for Nova's ``build123d -> KSP`` part pipeline:
  - ``novaTruss``: 1.25 m interface, 2.0 m long 3-bay structural truss with
    machined aluminum end rings and dark anodized tubular spaceframe.
"""

from __future__ import annotations

import math

from build123d import (
    Align,
    Axis,
    Box,
    Compound,
    Cylinder,
    GeomType,
    Location,
    Vector,
    chamfer,
)

from nova_parts import (
    AttachNode,
    BoxColliderSpec,
    KspPart,
    MaterialSpec,
    MeshPart,
    TextureSpec,
)

# Shared materials (reproducible procedural textures with specular gloss in alpha)
MAT_FRAME = MaterialSpec(
    name="nova_truss_frame",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_truss_frame",
        style="anodized_metal",
        base_rgb=(64, 70, 78),
        specular=125,
        grain=0.07,
        size=256,
        seed=101,
        normal_map=True,
        bump_strength=0.25,
    ),
    spec_color=(0.55, 0.58, 0.62, 1.0),
    shininess=0.45,
)

MAT_ALUMINUM = MaterialSpec(
    name="nova_truss_aluminum",
    shader="KSP/Bumped Specular",
    texture=TextureSpec(
        name="nova_truss_aluminum",
        style="brushed_aluminum",
        base_rgb=(156, 162, 170),
        specular=145,
        grain=0.07,
        size=256,
        seed=202,
        normal_map=True,
        bump_strength=0.22,
    ),
    spec_color=(0.60, 0.63, 0.68, 1.0),
    shininess=0.48,
)


def _strut_between(p0: Vector, p1: Vector, radius: float) -> Cylinder:
    """Create a cylindrical strut connecting ``p0`` to ``p1`` in CAD coordinates."""
    diff = p1 - p0
    length = diff.length
    if length < 1e-6:
        raise ValueError("Zero-length strut")
    mid = (p0 + p1) * 0.5
    direction = diff.normalized()

    # Build rotation aligning +Z onto `direction`
    z_axis = Vector(0, 0, 1)
    dot = max(-1.0, min(1.0, z_axis.dot(direction)))
    if dot > 1.0 - 1e-6:
        cyl = Cylinder(radius, length, align=(Align.CENTER, Align.CENTER, Align.CENTER))
        return cyl.move(Location(mid))
    if dot < -1.0 + 1e-6:
        cyl = Cylinder(radius, length, align=(Align.CENTER, Align.CENTER, Align.CENTER))
        return cyl.rotate(Axis.X, 180.0).move(Location(mid))

    rot_axis = z_axis.cross(direction).normalized()
    angle_deg = math.degrees(math.acos(dot))
    cyl = Cylinder(radius, length, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    return cyl.rotate(Axis((0, 0, 0), rot_axis), angle_deg).move(Location(mid))


def _make_end_ring(ring_od: float, ring_id: float, ring_h: float, z_center: float, n_lugs: int = 8) -> Compound:
    """Machined 1.25 m interface ring with beveled outer rim and radial bolt bosses."""
    outer = Cylinder(ring_od * 0.5, ring_h, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    inner = Cylinder(ring_id * 0.5, ring_h + 0.01, align=(Align.CENTER, Align.CENTER, Align.CENTER))
    ring = outer - inner
    # Chamfer outer top/bottom circular edges for crisp specular highlights
    outer_edges = [
        e for e in ring.edges()
        if e.geom_type == GeomType.CIRCLE and abs(e.radius - ring_od * 0.5) < 1e-3
    ]
    if outer_edges:
        ring = chamfer(outer_edges, length=min(0.008, ring_h * 0.2))

    parts = [ring.move(Location((0, 0, z_center)))]

    # Radial stiffening gussets on the interior side of each end ring (never poking past the mating plane)
    inward_sign = -1.0 if z_center > 0 else 1.0
    lug_r = 0.5 * (ring_od * 0.5 + ring_id * 0.5)
    lug_rad_w = (ring_od - ring_id) * 0.44
    gusset_h = ring_h * 0.55
    gusset_z = z_center + inward_sign * (ring_h * 0.5 + gusset_h * 0.5 - 0.004)
    for i in range(n_lugs):
        angle = i * (360.0 / n_lugs) + 22.5
        rad = math.radians(angle)
        lx = lug_r * math.cos(rad)
        ly = lug_r * math.sin(rad)
        boss = Box(lug_rad_w, 0.045, gusset_h, align=(Align.CENTER, Align.CENTER, Align.CENTER))
        boss = boss.rotate(Axis.Z, angle).move(Location((lx, ly, gusset_z)))
        parts.append(boss)

    return Compound(children=parts)


def make_structural_truss(
    *,
    name: str = "novaTruss",
    title: str = "Nova 1.25m Structural Truss",
    description: str = (
        "Lightweight 1.25 m spaceframe structural truss with machined aluminum "
        "interface rings and cross-braced anodized longerons."
    ),
    length: float = 2.0,
    ring_od: float = 1.25,
    ring_id: float = 0.86,
    ring_h: float = 0.06,
    frame_half: float = 0.40,
    longeron_r: float = 0.036,
    batten_r: float = 0.024,
    diag_r: float = 0.020,
    bays: int = 3,
    dry_mass_kg: float = 180.0,
) -> KspPart:
    """Construct a parametric structural truss ``KspPart`` in build123d (metres, Z-up)."""
    half_len = length * 0.5
    inner_half_z = half_len - ring_h * 0.5
    bay_z = [
        -inner_half_z + (2.0 * inner_half_z) * (i / bays)
        for i in range(bays + 1)
    ]

    corners_xy = [
        (frame_half, frame_half),
        (-frame_half, frame_half),
        (-frame_half, -frame_half),
        (frame_half, -frame_half),
    ]

    # --- Machined aluminum hardware: end rings + bay junction collars ---
    hardware_shapes = [
        _make_end_ring(ring_od, ring_id, ring_h, z_center=half_len - ring_h * 0.5),
        _make_end_ring(ring_od, ring_id, ring_h, z_center=-half_len + ring_h * 0.5),
    ]
    # Node collars at intermediate bay junctions
    collar_r = longeron_r * 1.38
    collar_h = 0.075
    for z in bay_z[1:-1]:
        for cx, cy in corners_xy:
            collar = Cylinder(collar_r, collar_h, align=(Align.CENTER, Align.CENTER, Align.CENTER))
            hardware_shapes.append(collar.move(Location((cx, cy, z))))

    # --- Dark anodized structural frame: longerons, battens, Warren diagonals ---
    frame_shapes = []

    # 4 corner longerons spanning end-ring to end-ring
    longeron_len = length - ring_h
    for cx, cy in corners_xy:
        rail = Cylinder(longeron_r, longeron_len, align=(Align.CENTER, Align.CENTER, Align.CENTER))
        frame_shapes.append(rail.move(Location((cx, cy, 0.0))))

    # Horizontal batten struts at intermediate bay stations
    for z in bay_z[1:-1]:
        for i in range(4):
            x0, y0 = corners_xy[i]
            x1, y1 = corners_xy[(i + 1) % 4]
            frame_shapes.append(_strut_between(Vector(x0, y0, z), Vector(x1, y1, z), batten_r))

    # Alternating Warren diagonal cross-bracing on all 4 side faces
    for bay_idx in range(bays):
        z0 = bay_z[bay_idx]
        z1 = bay_z[bay_idx + 1]
        for face_idx in range(4):
            x0, y0 = corners_xy[face_idx]
            x1, y1 = corners_xy[(face_idx + 1) % 4]
            if (bay_idx + face_idx) % 2 == 0:
                p_start = Vector(x0, y0, z0)
                p_end = Vector(x1, y1, z1)
            else:
                p_start = Vector(x1, y1, z0)
                p_end = Vector(x0, y0, z1)
            frame_shapes.append(_strut_between(p_start, p_end, diag_r))

    hardware_compound = Compound(children=hardware_shapes)
    frame_compound = Compound(children=frame_shapes)

    # Outer width of the structural frame (for flush surface attachment)
    frame_outer = 2.0 * (frame_half + longeron_r)
    ring_col_w = ring_od * 0.88

    return KspPart(
        name=name,
        title=title,
        description=description,
        meshes=(
            MeshPart(
                name="truss_rings",
                shape=hardware_compound,
                material=MAT_ALUMINUM,
                uv_scale=0.6,
                linear_deflection=0.002,
                angular_deflection=0.25,
            ),
            MeshPart(
                name="truss_frame",
                shape=frame_compound,
                material=MAT_FRAME,
                uv_scale=0.5,
                linear_deflection=0.002,
                angular_deflection=0.30,
            ),
        ),
        colliders=(
            # Central frame envelope collider makes side surface-attachment reliable in the VAB
            BoxColliderSpec(
                name="col_frame",
                center_cad=(0.0, 0.0, 0.0),
                size_cad=(frame_outer, frame_outer, length - 2.0 * ring_h),
            ),
            BoxColliderSpec(
                name="col_ring_top",
                center_cad=(0.0, 0.0, half_len - ring_h * 0.5),
                size_cad=(ring_col_w, ring_col_w, ring_h),
            ),
            BoxColliderSpec(
                name="col_ring_bottom",
                center_cad=(0.0, 0.0, -half_len + ring_h * 0.5),
                size_cad=(ring_col_w, ring_col_w, ring_h),
            ),
        ),
        attach_nodes=(
            AttachNode("stack_top", position_cad=(0.0, 0.0, half_len), direction_cad=(0.0, 0.0, 1.0), size=1),
            AttachNode("stack_bottom", position_cad=(0.0, 0.0, -half_len), direction_cad=(0.0, 0.0, -1.0), size=1),
            AttachNode("attach", position_cad=(frame_outer * 0.5, 0.0, 0.0), direction_cad=(1.0, 0.0, 0.0)),
        ),
        dry_mass_kg=dry_mass_kg,
        category="Structural",
        tech_required="start",
        entry_cost=1200,
        cost=180,
        attach_rules=(1, 1, 1, 1, 0),
        crash_tolerance=50.0,
        breaking_force=250.0,
        breaking_torque=250.0,
        max_temp=2000.0,
        bulkhead_profiles="size1, srf",
        tags="nova structural truss girder frame spaceframe",
    )


PARTS = {
    "novaTruss": make_structural_truss,
}
