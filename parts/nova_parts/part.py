"""Declarative KSP part specification and build pipeline from build123d geometry."""

from __future__ import annotations

import math
import shutil
from dataclasses import dataclass, field
from pathlib import Path

from build123d import Shape

from .animate import AnimationSpec, cad_axis_angle_to_unity_quat
from .drag_cube import DragCube, compute_drag_cube
from .mu import (
    Color,
    MuBoxCollider,
    MuCapsuleCollider,
    MuCollider,
    MuMaterial,
    MuMesh,
    MuMeshCollider,
    MuModel,
    MuObject,
    MuRenderer,
    MuShaderProperty,
    MuSphereCollider,
    MuTagAndLayer,
    MuTexEnv,
    MuTexture,
    Quat,
    ShaderPropertyType,
    TextureType,
    Vec3,
    write_mu,
)
from .tessellate import cad_to_unity_dir, cad_to_unity_point, mesh_bounds, tessellate_shape
from .textures import TextureSpec, write_procedural_textures


@dataclass(frozen=True)
class AttachNode:
    """KSP attach node specified in build123d CAD coordinates (Z-up)."""

    id: str  # e.g. "stack_top", "stack_bottom", "attach"
    position_cad: Vec3
    direction_cad: Vec3
    size: int = 1  # KSP bulkhead size (0=0.625m, 1=1.25m, 2=2.5m, 3=3.75m); ignored for node_attach

    def to_cfg_line(self, scale: float = 1.0) -> str:
        px, py, pz = cad_to_unity_point(*self.position_cad, scale=scale)
        dx, dy, dz = cad_to_unity_dir(*self.direction_cad)
        key = "node_attach" if self.id == "attach" else f"node_{self.id}"
        if self.id == "attach":
            return f"{key} = {px:.6g}, {py:.6g}, {pz:.6g}, {dx:.6g}, {dy:.6g}, {dz:.6g}"
        return f"{key} = {px:.6g}, {py:.6g}, {pz:.6g}, {dx:.6g}, {dy:.6g}, {dz:.6g}, {self.size}"


@dataclass(frozen=True)
class MaterialSpec:
    """KSP shader material definition."""

    name: str
    shader: str = "KSP/Specular"
    texture: TextureSpec | Path | None = None
    normal_texture: Path | None = None
    color: Color = (1.0, 1.0, 1.0, 1.0)
    spec_color: Color = (0.5, 0.5, 0.5, 1.0)
    shininess: float = 0.4


@dataclass(frozen=True)
class MeshPart:
    """A visual build123d solid/compound assigned to one material."""

    name: str
    shape: Shape
    material: MaterialSpec
    uv_scale: float = 1.0
    linear_deflection: float = 0.002
    angular_deflection: float = 0.25
    cast_shadows: bool = True
    receive_shadows: bool = True


@dataclass(frozen=True)
class BoxColliderSpec:
    """Axis-aligned box collider in CAD coordinates (Z-up)."""

    name: str
    center_cad: Vec3
    size_cad: Vec3
    is_trigger: bool = False


@dataclass(frozen=True)
class SphereColliderSpec:
    """Sphere collider in CAD coordinates (Z-up)."""

    name: str
    center_cad: Vec3
    radius_cad: float
    is_trigger: bool = False


@dataclass(frozen=True)
class CapsuleColliderSpec:
    """Capsule collider in CAD coordinates (Z-up). ``axis_cad`` is 'X', 'Y', or 'Z'."""

    name: str
    center_cad: Vec3
    radius_cad: float
    height_cad: float
    axis_cad: str = "Z"
    is_trigger: bool = False


@dataclass(frozen=True)
class MeshColliderSpec:
    """Convex mesh collider tessellated from a build123d solid (keep < 255 tris for PhysX)."""

    name: str
    shape: Shape
    linear_deflection: float = 0.01
    angular_deflection: float = 0.5
    is_trigger: bool = False


ColliderSpec = BoxColliderSpec | SphereColliderSpec | CapsuleColliderSpec | MeshColliderSpec


@dataclass(frozen=True)
class TransformSpec:
    """Named empty Unity transform (e.g. ``thrustTransform``, ``suncatcher``) in CAD coords."""

    name: str
    position_cad: Vec3 = (0.0, 0.0, 0.0)
    # Unity forward (+Z) direction expressed in CAD coordinates; None = identity rotation.
    forward_cad: Vec3 | None = None
    rotation_axis_cad: Vec3 | None = None
    rotation_deg: float = 0.0
    children: tuple[TransformSpec, ...] = ()
    meshes: tuple[MeshPart, ...] = ()
    colliders: tuple[ColliderSpec, ...] = ()


@dataclass(frozen=True)
class KspPart:
    """Complete buildable KSP part specification."""

    name: str  # KSP PART name (avoid '_' since KSP converts '_' -> '.')
    title: str
    description: str
    meshes: tuple[MeshPart, ...]
    colliders: tuple[ColliderSpec, ...]
    attach_nodes: tuple[AttachNode, ...]
    dry_mass_kg: float  # written to PART.cfg as tonnes; authoritative sim mass lives in data/Parts/Nova/
    manufacturer: str = "Hypergolic Systems"
    author: str = "Nova"
    category: str = "Structural"
    tech_required: str = "start"
    entry_cost: int = 1000
    cost: int = 150
    attach_rules: tuple[int, int, int, int, int] = (1, 1, 1, 1, 0)
    crash_tolerance: float = 40.0
    breaking_force: float = 200.0
    breaking_torque: float = 200.0
    max_temp: float = 2000.0
    bulkhead_profiles: str = "size1, srf"
    tags: str = "nova structural"
    cad_scale: float = 1.0  # 1.0 if build123d geometry is in metres; 0.001 if millimetres
    transforms: tuple[TransformSpec, ...] = ()
    animation: AnimationSpec | None = None
    drag_cube_resolution: int = 96


@dataclass(frozen=True)
class BuiltPart:
    """Summary of a built KSP part."""

    name: str
    out_dir: Path
    mu_path: Path
    cfg_path: Path
    texture_paths: tuple[Path, ...]
    vertex_count: int
    triangle_count: int
    collider_count: int
    bounds_center: Vec3
    bounds_size: Vec3
    drag_cube: DragCube


def _quat_from_unity_forward(fwd: Vec3) -> Quat:
    """Compute a Unity quaternion rotating ``(0, 0, 1)`` onto ``fwd``."""
    fx, fy, fz = fwd
    length = math.sqrt(fx * fx + fy * fy + fz * fz)
    if length < 1e-12:
        return (0.0, 0.0, 0.0, 1.0)
    fx, fy, fz = fx / length, fy / length, fz / length
    dot = fz
    if dot > 1.0 - 1e-6:
        return (0.0, 0.0, 0.0, 1.0)
    if dot < -1.0 + 1e-6:
        return (0.0, 1.0, 0.0, 0.0)
    ax, ay, az = -fy, fx, 0.0
    angle = math.acos(max(-1.0, min(1.0, dot)))
    alen = math.sqrt(ax * ax + ay * ay + az * az)
    s = math.sin(angle * 0.5) / alen
    return (ax * s, ay * s, az * s, math.cos(angle * 0.5))


def _build_material(
    mat_spec: MaterialSpec,
    assets_dir: Path,
    textures: list[MuTexture],
    texture_index_by_name: dict[str, int],
    written_textures: list[Path],
) -> tuple[MuMaterial, bool]:
    """Emit textures for ``mat_spec`` into ``assets_dir`` and return ``(MuMaterial, needs_tangents)``."""
    main_tex_idx = -1
    bump_tex_idx = -1

    def register_texture(filename: str, tex_type: TextureType) -> int:
        if filename in texture_index_by_name:
            return texture_index_by_name[filename]
        idx = len(textures)
        textures.append(MuTexture(name=filename, tex_type=tex_type))
        texture_index_by_name[filename] = idx
        return idx

    if isinstance(mat_spec.texture, TextureSpec):
        albedo_file, nrm_file = write_procedural_textures(mat_spec.texture, assets_dir)
        written_textures.append(assets_dir / albedo_file)
        main_tex_idx = register_texture(albedo_file, TextureType.TEXTURE)
        if nrm_file is not None:
            written_textures.append(assets_dir / nrm_file)
            bump_tex_idx = register_texture(nrm_file, TextureType.NORMAL_MAP)
    elif isinstance(mat_spec.texture, Path):
        dest = assets_dir / mat_spec.texture.name
        if mat_spec.texture.resolve() != dest.resolve():
            shutil.copy2(mat_spec.texture, dest)
        written_textures.append(dest)
        main_tex_idx = register_texture(mat_spec.texture.name, TextureType.TEXTURE)

    if mat_spec.normal_texture is not None:
        dest = assets_dir / mat_spec.normal_texture.name
        if mat_spec.normal_texture.resolve() != dest.resolve():
            shutil.copy2(mat_spec.normal_texture, dest)
        written_textures.append(dest)
        bump_tex_idx = register_texture(mat_spec.normal_texture.name, TextureType.NORMAL_MAP)

    shader = mat_spec.shader
    uses_bump = bump_tex_idx >= 0 or "Bumped" in shader
    uses_spec = "Specular" in shader

    props: list[MuShaderProperty] = [
        MuShaderProperty("_MainTex", ShaderPropertyType.TEX_ENV, MuTexEnv(index=main_tex_idx)),
    ]
    if bump_tex_idx >= 0:
        props.append(MuShaderProperty("_BumpMap", ShaderPropertyType.TEX_ENV, MuTexEnv(index=bump_tex_idx)))
    props.append(MuShaderProperty("_Color", ShaderPropertyType.COLOR, mat_spec.color))
    if uses_spec:
        props.append(MuShaderProperty("_SpecColor", ShaderPropertyType.COLOR, mat_spec.spec_color))
        props.append(MuShaderProperty("_Shininess", ShaderPropertyType.RANGE, mat_spec.shininess))
    # Standard KSP part shader uniforms (hover highlight rim, thermal glow, opacity)
    props.extend(
        [
            MuShaderProperty("_Opacity", ShaderPropertyType.RANGE, 1.0),
            MuShaderProperty("_RimFalloff", ShaderPropertyType.RANGE, 0.1),
            MuShaderProperty("_RimColor", ShaderPropertyType.COLOR, (0.0, 0.0, 0.0, 0.0)),
            MuShaderProperty("_TemperatureColor", ShaderPropertyType.COLOR, (0.0, 0.0, 0.0, 0.0)),
            MuShaderProperty("_BurnColor", ShaderPropertyType.COLOR, (1.0, 1.0, 1.0, 1.0)),
            MuShaderProperty("_UnderwaterFogFactor", ShaderPropertyType.RANGE, 0.0),
        ]
    )
    return MuMaterial(name=mat_spec.name, shader=shader, properties=props), uses_bump


def _collider_to_mu_object(spec: ColliderSpec, scale: float) -> MuObject:
    col: MuCollider
    if isinstance(spec, BoxColliderSpec):
        center = cad_to_unity_point(*spec.center_cad, scale=scale)
        sx, sy, sz = spec.size_cad
        size = (abs(sx * scale), abs(sz * scale), abs(sy * scale))
        col = MuBoxCollider(size=size, center=center, is_trigger=spec.is_trigger)
    elif isinstance(spec, SphereColliderSpec):
        center = cad_to_unity_point(*spec.center_cad, scale=scale)
        col = MuSphereCollider(radius=abs(spec.radius_cad * scale), center=center, is_trigger=spec.is_trigger)
    elif isinstance(spec, CapsuleColliderSpec):
        center = cad_to_unity_point(*spec.center_cad, scale=scale)
        axis_map = {"X": 0, "Z": 1, "Y": 2}
        direction = axis_map[spec.axis_cad.upper()]
        col = MuCapsuleCollider(
            radius=abs(spec.radius_cad * scale),
            height=abs(spec.height_cad * scale),
            direction=direction,
            center=center,
            is_trigger=spec.is_trigger,
        )
    elif isinstance(spec, MeshColliderSpec):
        col_mesh = tessellate_shape(
            spec.shape,
            linear_deflection=spec.linear_deflection,
            angular_deflection=spec.angular_deflection,
            scale=scale,
        )
        col = MuMeshCollider(mesh=col_mesh, convex=True, is_trigger=spec.is_trigger)
    else:
        raise TypeError(f"Unsupported collider spec: {type(spec)}")

    return MuObject(
        name=spec.name,
        tag_and_layer=MuTagAndLayer(tag="Untagged", layer=0),
        colliders=[col],
    )


def _render_part_cfg(part: KspPart, drag_cube: DragCube, model_url: str) -> str:
    """Render KSP's ``PART { ... }`` ConfigNode text."""
    if "_" in part.name:
        raise ValueError(
            f"Part name {part.name!r} contains '_': KSP converts '_' to '.' in AvailablePart.name. "
            "Use camelCase or '.'-free names so KSP and Nova definitions match verbatim."
        )
    lines = [
        "// Generated by nova-parts from build123d — do not hand-edit.",
        f"// Authoritative Nova simulation definition lives in data/Parts/Nova/{part.name}.toml.",
        "PART",
        "{",
        f"\tname = {part.name}",
        "\tmodule = Part",
        f"\tauthor = {part.author}",
        "\tMODEL",
        "\t{",
        f"\t\tmodel = {model_url}",
        "\t}",
        "\trescaleFactor = 1",
    ]
    for node in part.attach_nodes:
        lines.append(f"\t{node.to_cfg_line(scale=part.cad_scale)}")

    rules = ",".join(str(r) for r in part.attach_rules)
    mass_t = part.dry_mass_kg / 1000.0
    lines.extend(
        [
            f"\tTechRequired = {part.tech_required}",
            f"\tentryCost = {part.entry_cost}",
            f"\tcost = {part.cost}",
            f"\tcategory = {part.category}",
            "\tsubcategory = 0",
            f"\ttitle = {part.title}",
            f"\tmanufacturer = {part.manufacturer}",
            f"\tdescription = {part.description}",
            f"\tattachRules = {rules}",
            f"\tmass = {mass_t:.6g}",
            "\tdragModelType = default",
            "\tmaximum_drag = 0.2",
            "\tminimum_drag = 0.2",
            "\tangularDrag = 1",
            f"\tcrashTolerance = {part.crash_tolerance:g}",
            f"\tbreakingForce = {part.breaking_force:g}",
            f"\tbreakingTorque = {part.breaking_torque:g}",
            f"\tmaxTemp = {part.max_temp:g}",
            f"\tbulkheadProfiles = {part.bulkhead_profiles}",
            f"\ttags = {part.tags}",
            "\tDRAG_CUBE",
            "\t{",
            f"\t\t{drag_cube.to_cfg_line('Default')}",
            "\t}",
            "}",
            "",
        ]
    )
    return "\n".join(lines)


def build_part(
    part: KspPart,
    out_root: str | Path,
    *,
    model_url_prefix: str = "Nova/Parts/Assets",
) -> BuiltPart:
    """Build ``part`` into the shared ``Assets/`` layout under ``out_root``.

    Output layout (mirrors Squad's modern shared-texture layout):
      - ``<out_root>/<part.name>.cfg`` (references ``MODEL { model = <model_url_prefix>/<part.name> }``)
      - ``<out_root>/Assets/<part.name>.mu``
      - ``<out_root>/Assets/<texture>.png`` (shared across all parts using the same material)
    """
    out_root_path = Path(out_root)
    assets_dir = out_root_path / "Assets"
    assets_dir.mkdir(parents=True, exist_ok=True)

    materials: list[MuMaterial] = []
    material_index_by_name: dict[str, int] = {}
    material_needs_tangents: dict[str, bool] = {}
    textures: list[MuTexture] = []
    texture_index_by_name: dict[str, int] = {}
    written_textures: list[Path] = []

    visual_meshes: list[MuMesh] = []
    total_verts = 0
    total_tris = 0
    total_colliders = 0

    def build_mesh_obj(mp: MeshPart) -> MuObject:
        nonlocal total_verts, total_tris
        if mp.material.name not in material_index_by_name:
            mu_mat, needs_tangents = _build_material(
                mp.material,
                assets_dir,
                textures,
                texture_index_by_name,
                written_textures,
            )
            material_index_by_name[mp.material.name] = len(materials)
            material_needs_tangents[mp.material.name] = needs_tangents
            materials.append(mu_mat)

        mat_idx = material_index_by_name[mp.material.name]
        needs_tangents = material_needs_tangents[mp.material.name]

        mu_mesh = tessellate_shape(
            mp.shape,
            linear_deflection=mp.linear_deflection,
            angular_deflection=mp.angular_deflection,
            scale=part.cad_scale,
            uv_scale=mp.uv_scale,
            include_tangents=needs_tangents,
        )
        visual_meshes.append(mu_mesh)
        total_verts += len(mu_mesh.verts)
        total_tris += sum(len(s) // 3 for s in mu_mesh.submeshes)

        return MuObject(
            name=mp.name,
            tag_and_layer=MuTagAndLayer(tag="Untagged", layer=0),
            mesh=mu_mesh,
            renderer=MuRenderer(
                materials=[mat_idx],
                cast_shadows=mp.cast_shadows,
                receive_shadows=mp.receive_shadows,
            ),
        )

    def build_transform_obj(tr: TransformSpec) -> MuObject:
        nonlocal total_colliders
        pos = cad_to_unity_point(*tr.position_cad, scale=part.cad_scale)
        if tr.rotation_axis_cad is not None:
            rot = cad_axis_angle_to_unity_quat(tr.rotation_axis_cad, tr.rotation_deg)
        elif tr.forward_cad is not None:
            rot = _quat_from_unity_forward(cad_to_unity_dir(*tr.forward_cad))
        else:
            rot = (0.0, 0.0, 0.0, 1.0)

        sub_children: list[MuObject] = []
        for mp in tr.meshes:
            sub_children.append(build_mesh_obj(mp))
        for col_spec in tr.colliders:
            sub_children.append(_collider_to_mu_object(col_spec, scale=part.cad_scale))
            total_colliders += 1
        for child_tr in tr.children:
            sub_children.append(build_transform_obj(child_tr))

        return MuObject(
            name=tr.name,
            position=pos,
            rotation=rot,
            tag_and_layer=MuTagAndLayer(tag="Untagged", layer=0),
            children=sub_children,
        )

    children: list[MuObject] = []
    for mp in part.meshes:
        children.append(build_mesh_obj(mp))
    for col_spec in part.colliders:
        children.append(_collider_to_mu_object(col_spec, scale=part.cad_scale))
        total_colliders += 1
    for tr in part.transforms:
        children.append(build_transform_obj(tr))

    bounds_center, bounds_size = mesh_bounds(visual_meshes)
    mu_anim = part.animation.to_mu(bounds_center, bounds_size) if part.animation is not None else None

    root = MuObject(
        name=part.name,
        tag_and_layer=MuTagAndLayer(tag="Untagged", layer=0),
        animation=mu_anim,
        children=children,
    )
    model = MuModel(name=part.name, root=root, materials=materials, textures=textures)
    mu_path = write_mu(model, assets_dir / f"{part.name}.mu")

    drag_cube = compute_drag_cube(visual_meshes, resolution=part.drag_cube_resolution)
    cfg_path = out_root_path / f"{part.name}.cfg"
    model_url = f"{model_url_prefix.rstrip('/')}/{part.name}"
    cfg_path.write_text(_render_part_cfg(part, drag_cube, model_url), encoding="utf-8")

    return BuiltPart(
        name=part.name,
        out_dir=out_root_path,
        mu_path=mu_path,
        cfg_path=cfg_path,
        texture_paths=tuple(dict.fromkeys(written_textures)),
        vertex_count=total_verts,
        triangle_count=total_tris,
        collider_count=total_colliders,
        bounds_center=bounds_center,
        bounds_size=bounds_size,
        drag_cube=drag_cube,
    )
