"""Parametric structural spaceframe truss built with build123d.

Uses Nova's shared CAD primitives (``nova_parts.primitives``) and aerospace
material palette (``nova_parts.materials``).
"""

from __future__ import annotations

from build123d import Align, Compound, Cylinder, Location, Vector

from nova_parts import (
    AttachNode,
    BoxColliderSpec,
    KspPart,
    MeshPart,
    materials,
    primitives,
)


def make_structural_truss(
    *,
    name: str = "novaTruss",
    title: str = "Nova 1.25m Structural Truss",
    description: str = (
        "Lightweight 1.25 m spaceframe structural truss with machined aluminum "
        "interface rings and cross-braced anodized longerons."
    ),
    length: float = 2.0,
    ring_od: float = primitives.SIZE_1,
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
    bay_z = [-inner_half_z + (2.0 * inner_half_z) * (i / bays) for i in range(bays + 1)]

    corners_xy = [
        (frame_half, frame_half),
        (-frame_half, frame_half),
        (-frame_half, -frame_half),
        (frame_half, -frame_half),
    ]

    # --- Machined aluminum hardware: end interface rings + bay junction collars ---
    hardware_shapes = [
        primitives.interface_ring(
            ring_od,
            ring_id,
            ring_h,
            z_center=half_len - ring_h * 0.5,
            gusset_inward=-1.0,
        ),
        primitives.interface_ring(
            ring_od,
            ring_id,
            ring_h,
            z_center=-half_len + ring_h * 0.5,
            gusset_inward=+1.0,
        ),
    ]
    collar_r = longeron_r * 1.38
    collar_h = 0.075
    for z in bay_z[1:-1]:
        for cx, cy in corners_xy:
            hardware_shapes.append(primitives.collar(collar_r, collar_h, (cx, cy, z)))

    # --- Dark anodized structural frame: longerons, battens, Warren diagonals ---
    frame_shapes = []
    longeron_len = length - ring_h
    for cx, cy in corners_xy:
        rail = Cylinder(longeron_r, longeron_len, align=(Align.CENTER, Align.CENTER, Align.CENTER))
        frame_shapes.append(rail.move(Location((cx, cy, 0.0))))

    for z in bay_z[1:-1]:
        for i in range(4):
            x0, y0 = corners_xy[i]
            x1, y1 = corners_xy[(i + 1) % 4]
            frame_shapes.append(primitives.strut_between(Vector(x0, y0, z), Vector(x1, y1, z), batten_r))

    for bay_idx in range(bays):
        z0 = bay_z[bay_idx]
        z1 = bay_z[bay_idx + 1]
        for face_idx in range(4):
            x0, y0 = corners_xy[face_idx]
            x1, y1 = corners_xy[(face_idx + 1) % 4]
            if (bay_idx + face_idx) % 2 == 0:
                p_start, p_end = Vector(x0, y0, z0), Vector(x1, y1, z1)
            else:
                p_start, p_end = Vector(x1, y1, z0), Vector(x0, y0, z1)
            frame_shapes.append(primitives.strut_between(p_start, p_end, diag_r))

    frame_outer = 2.0 * (frame_half + longeron_r)
    ring_col_w = ring_od * 0.88
    node_size, profile = primitives.bulkhead_info(ring_od)

    return KspPart(
        name=name,
        title=title,
        description=description,
        meshes=(
            MeshPart(
                name="truss_rings",
                shape=Compound(children=hardware_shapes),
                material=materials.BRUSHED_ALUMINUM,
                uv_scale=0.6,
                linear_deflection=0.002,
                angular_deflection=0.25,
            ),
            MeshPart(
                name="truss_frame",
                shape=Compound(children=frame_shapes),
                material=materials.ANODIZED_CHARCOAL,
                uv_scale=0.5,
                linear_deflection=0.002,
                angular_deflection=0.30,
            ),
        ),
        colliders=(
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
            AttachNode("stack_top", position_cad=(0.0, 0.0, half_len), direction_cad=(0.0, 0.0, 1.0), size=node_size),
            AttachNode("stack_bottom", position_cad=(0.0, 0.0, -half_len), direction_cad=(0.0, 0.0, -1.0), size=node_size),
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
        bulkhead_profiles=f"{profile}, srf",
        tags="nova structural truss girder frame spaceframe",
    )


PARTS = {
    "novaTruss": make_structural_truss,
}
