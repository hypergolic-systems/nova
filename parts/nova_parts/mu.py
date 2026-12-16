"""Pure-Python KSP `.mu` binary format (v4) writer and reader.

Implemented directly against KSP 1.12.5's ``PartReader.cs`` and ``PartToolsLib``
enums so that generated ``.mu`` files load natively in KSP without Unity or
Blender.

Coordinate system: Unity left-handed Y-up (metres).
  - ``+X``: right
  - ``+Y``: up (stack axis)
  - ``+Z``: forward
Front-facing triangle winding is clockwise when viewed from outside (matching
Unity's ``Vector3.Cross(v1 - v0, v2 - v0)`` outward normal convention).
"""

from __future__ import annotations

import io
import struct
from dataclasses import dataclass, field
from enum import IntEnum
from pathlib import Path
from typing import BinaryIO, Sequence


MAGIC_MODEL_BINARY = 76543
MU_VERSION = 4


class EntryType(IntEnum):
    CHILD_TRANSFORM_START = 0
    CHILD_TRANSFORM_END = 1
    ANIMATION = 2
    MESH_COLLIDER = 3
    SPHERE_COLLIDER = 4
    CAPSULE_COLLIDER = 5
    BOX_COLLIDER = 6
    MESH_FILTER = 7
    MESH_RENDERER = 8
    SKINNED_MESH_RENDERER = 9
    MATERIALS = 10
    MATERIAL = 11
    TEXTURES = 12
    MESH_START = 13
    MESH_VERTS = 14
    MESH_UV = 15
    MESH_UV2 = 16
    MESH_NORMALS = 17
    MESH_TANGENTS = 18
    MESH_TRIANGLES = 19
    MESH_BONE_WEIGHTS = 20
    MESH_BIND_POSES = 21
    MESH_END = 22
    LIGHT = 23
    TAG_AND_LAYER = 24
    MESH_COLLIDER2 = 25
    SPHERE_COLLIDER2 = 26
    CAPSULE_COLLIDER2 = 27
    BOX_COLLIDER2 = 28
    WHEEL_COLLIDER = 29
    CAMERA = 30
    PARTICLE_EMITTER = 31
    MESH_VERTEX_COLORS = 32


class ShaderPropertyType(IntEnum):
    COLOR = 0
    VECTOR = 1
    FLOAT = 2
    RANGE = 3
    TEX_ENV = 4


class TextureType(IntEnum):
    TEXTURE = 0
    NORMAL_MAP = 1


class AnimationType(IntEnum):
    TRANSFORM = 0
    MATERIAL = 1
    LIGHT = 2
    AUDIO_SOURCE = 3
    PARTICLE_EMITTER = 4


class WrapMode(IntEnum):
    DEFAULT = 0
    ONCE = 1
    LOOP = 2
    PING_PONG = 4
    CLAMP_FOREVER = 8


class LegacyShaderType(IntEnum):
    CUSTOM = 0
    DIFFUSE = 1
    SPECULAR = 2
    BUMPED = 3
    BUMPED_SPECULAR = 4
    EMISSIVE = 5
    EMISSIVE_SPECULAR = 6
    EMISSIVE_BUMPED_SPECULAR = 7
    ALPHA_CUTOUT = 8
    ALPHA_CUTOUT_BUMPED = 9
    ALPHA = 10
    ALPHA_SPECULAR = 11
    ALPHA_UNLIT = 12
    UNLIT = 13
    PARTICLE_ALPHA = 14
    PARTICLE_ADDITIVE = 15
    BUMPED_SPECULAR_MAP = 16


# --- Data model ---------------------------------------------------------------

Vec2 = tuple[float, float]
Vec3 = tuple[float, float, float]
Vec4 = tuple[float, float, float, float]
Quat = tuple[float, float, float, float]  # Unity order: (x, y, z, w)
Color = tuple[float, float, float, float]  # (r, g, b, a)


@dataclass
class MuTexEnv:
    index: int = -1
    scale: Vec2 = (1.0, 1.0)
    offset: Vec2 = (0.0, 0.0)


@dataclass
class MuShaderProperty:
    name: str
    prop_type: ShaderPropertyType
    value: Color | Vec4 | float | MuTexEnv


@dataclass
class MuMaterial:
    name: str
    shader: str = "KSP/Specular"
    properties: list[MuShaderProperty] = field(default_factory=list)


@dataclass
class MuTexture:
    name: str
    tex_type: TextureType = TextureType.TEXTURE


@dataclass
class MuMesh:
    verts: list[Vec3] = field(default_factory=list)
    normals: list[Vec3] = field(default_factory=list)
    uvs: list[Vec2] = field(default_factory=list)
    uv2s: list[Vec2] = field(default_factory=list)
    tangents: list[Vec4] = field(default_factory=list)
    colors: list[tuple[int, int, int, int]] = field(default_factory=list)
    submeshes: list[list[int]] = field(default_factory=list)


@dataclass
class MuRenderer:
    materials: list[int] = field(default_factory=list)
    cast_shadows: bool = True
    receive_shadows: bool = True


@dataclass
class MuBoxCollider:
    size: Vec3
    center: Vec3 = (0.0, 0.0, 0.0)
    is_trigger: bool = False


@dataclass
class MuSphereCollider:
    radius: float
    center: Vec3 = (0.0, 0.0, 0.0)
    is_trigger: bool = False


@dataclass
class MuCapsuleCollider:
    radius: float
    height: float
    direction: int = 1  # 0=X, 1=Y, 2=Z
    center: Vec3 = (0.0, 0.0, 0.0)
    is_trigger: bool = False


@dataclass
class MuMeshCollider:
    mesh: MuMesh
    convex: bool = True
    is_trigger: bool = False


MuCollider = MuBoxCollider | MuSphereCollider | MuCapsuleCollider | MuMeshCollider


@dataclass
class MuTagAndLayer:
    tag: str = "Untagged"
    layer: int = 0


@dataclass
class MuKeyframe:
    time: float
    value: float
    in_tangent: float = 0.0
    out_tangent: float = 0.0
    tangent_mode: int = 0


@dataclass
class MuAnimationCurve:
    path: str
    property: str
    anim_type: AnimationType = AnimationType.TRANSFORM
    pre_wrap_mode: WrapMode = WrapMode.CLAMP_FOREVER
    post_wrap_mode: WrapMode = WrapMode.CLAMP_FOREVER
    keys: list[MuKeyframe] = field(default_factory=list)


@dataclass
class MuAnimationClip:
    name: str
    curves: list[MuAnimationCurve] = field(default_factory=list)
    bounds_center: Vec3 = (0.0, 0.0, 0.0)
    bounds_size: Vec3 = (0.0, 0.0, 0.0)
    wrap_mode: WrapMode = WrapMode.CLAMP_FOREVER


@dataclass
class MuAnimation:
    clips: list[MuAnimationClip] = field(default_factory=list)
    default_clip: str = ""
    play_automatically: bool = False


@dataclass
class MuObject:
    name: str
    position: Vec3 = (0.0, 0.0, 0.0)
    rotation: Quat = (0.0, 0.0, 0.0, 1.0)
    scale: Vec3 = (1.0, 1.0, 1.0)
    tag_and_layer: MuTagAndLayer | None = None
    mesh: MuMesh | None = None
    renderer: MuRenderer | None = None
    colliders: list[MuCollider] = field(default_factory=list)
    animation: MuAnimation | None = None
    children: list[MuObject] = field(default_factory=list)


@dataclass
class MuModel:
    name: str
    root: MuObject
    materials: list[MuMaterial] = field(default_factory=list)
    textures: list[MuTexture] = field(default_factory=list)
    version: int = MU_VERSION


# --- Binary primitives (.NET BinaryWriter / BinaryReader) ---------------------

def _write_7bit_int(buf: BinaryIO, value: int) -> None:
    if value < 0:
        raise ValueError(f"7-bit encoded int cannot be negative: {value}")
    while value >= 0x80:
        buf.write(bytes([(value & 0x7F) | 0x80]))
        value >>= 7
    buf.write(bytes([value]))


def _read_7bit_int(buf: BinaryIO) -> int:
    result = 0
    shift = 0
    while True:
        raw = buf.read(1)
        if not raw:
            raise EOFError("Unexpected EOF reading 7-bit int")
        b = raw[0]
        result |= (b & 0x7F) << shift
        if (b & 0x80) == 0:
            return result
        shift += 7
        if shift > 35:
            raise ValueError("Malformed 7-bit encoded int")


def _write_str(buf: BinaryIO, s: str) -> None:
    encoded = s.encode("utf-8")
    _write_7bit_int(buf, len(encoded))
    buf.write(encoded)


def _read_str(buf: BinaryIO) -> str:
    n = _read_7bit_int(buf)
    data = buf.read(n)
    if len(data) != n:
        raise EOFError(f"Unexpected EOF reading string of length {n}")
    return data.decode("utf-8")


def _write_i32(buf: BinaryIO, v: int) -> None:
    buf.write(struct.pack("<i", v))


def _read_i32(buf: BinaryIO) -> int:
    return struct.unpack("<i", _read_exact(buf, 4))[0]


def _write_f32(buf: BinaryIO, v: float) -> None:
    buf.write(struct.pack("<f", v))


def _read_f32(buf: BinaryIO) -> float:
    return struct.unpack("<f", _read_exact(buf, 4))[0]


def _write_bool(buf: BinaryIO, v: bool) -> None:
    buf.write(struct.pack("<?", bool(v)))


def _read_bool(buf: BinaryIO) -> bool:
    return struct.unpack("<?", _read_exact(buf, 1))[0]


def _write_vec2(buf: BinaryIO, v: Vec2) -> None:
    buf.write(struct.pack("<2f", v[0], v[1]))


def _read_vec2(buf: BinaryIO) -> Vec2:
    return struct.unpack("<2f", _read_exact(buf, 8))


def _write_vec3(buf: BinaryIO, v: Vec3) -> None:
    buf.write(struct.pack("<3f", v[0], v[1], v[2]))


def _read_vec3(buf: BinaryIO) -> Vec3:
    return struct.unpack("<3f", _read_exact(buf, 12))


def _write_vec4(buf: BinaryIO, v: Vec4) -> None:
    buf.write(struct.pack("<4f", v[0], v[1], v[2], v[3]))


def _read_vec4(buf: BinaryIO) -> Vec4:
    return struct.unpack("<4f", _read_exact(buf, 16))


def _read_exact(buf: BinaryIO, n: int) -> bytes:
    data = buf.read(n)
    if len(data) != n:
        raise EOFError(f"Unexpected EOF: expected {n} bytes, got {len(data)}")
    return data


# --- Writer -------------------------------------------------------------------

def _write_mesh(buf: BinaryIO, mesh: MuMesh) -> None:
    n_verts = len(mesh.verts)
    if mesh.normals and len(mesh.normals) != n_verts:
        raise ValueError(f"normals length {len(mesh.normals)} != verts length {n_verts}")
    if mesh.uvs and len(mesh.uvs) != n_verts:
        raise ValueError(f"uvs length {len(mesh.uvs)} != verts length {n_verts}")
    if mesh.uv2s and len(mesh.uv2s) != n_verts:
        raise ValueError(f"uv2s length {len(mesh.uv2s)} != verts length {n_verts}")
    if mesh.tangents and len(mesh.tangents) != n_verts:
        raise ValueError(f"tangents length {len(mesh.tangents)} != verts length {n_verts}")
    if mesh.colors and len(mesh.colors) != n_verts:
        raise ValueError(f"colors length {len(mesh.colors)} != verts length {n_verts}")

    _write_i32(buf, EntryType.MESH_START)
    _write_i32(buf, n_verts)
    _write_i32(buf, len(mesh.submeshes))

    if mesh.verts:
        _write_i32(buf, EntryType.MESH_VERTS)
        flat = [c for v in mesh.verts for c in v]
        buf.write(struct.pack(f"<{len(flat)}f", *flat))

    if mesh.uvs:
        _write_i32(buf, EntryType.MESH_UV)
        flat = [c for uv in mesh.uvs for c in uv]
        buf.write(struct.pack(f"<{len(flat)}f", *flat))

    if mesh.uv2s:
        _write_i32(buf, EntryType.MESH_UV2)
        flat = [c for uv in mesh.uv2s for c in uv]
        buf.write(struct.pack(f"<{len(flat)}f", *flat))

    if mesh.normals:
        _write_i32(buf, EntryType.MESH_NORMALS)
        flat = [c for n in mesh.normals for c in n]
        buf.write(struct.pack(f"<{len(flat)}f", *flat))

    if mesh.tangents:
        _write_i32(buf, EntryType.MESH_TANGENTS)
        flat = [c for t in mesh.tangents for c in t]
        buf.write(struct.pack(f"<{len(flat)}f", *flat))

    if mesh.colors:
        _write_i32(buf, EntryType.MESH_VERTEX_COLORS)
        flat_b = bytes(c for col in mesh.colors for c in col)
        buf.write(flat_b)

    for tris in mesh.submeshes:
        if len(tris) % 3 != 0:
            raise ValueError(f"triangle index count {len(tris)} is not a multiple of 3")
        _write_i32(buf, EntryType.MESH_TRIANGLES)
        _write_i32(buf, len(tris))
        buf.write(struct.pack(f"<{len(tris)}i", *tris))

    _write_i32(buf, EntryType.MESH_END)


def _write_collider(buf: BinaryIO, col: MuCollider) -> None:
    if isinstance(col, MuBoxCollider):
        _write_i32(buf, EntryType.BOX_COLLIDER2)
        _write_bool(buf, col.is_trigger)
        _write_vec3(buf, col.size)
        _write_vec3(buf, col.center)
    elif isinstance(col, MuSphereCollider):
        _write_i32(buf, EntryType.SPHERE_COLLIDER2)
        _write_bool(buf, col.is_trigger)
        _write_f32(buf, col.radius)
        _write_vec3(buf, col.center)
    elif isinstance(col, MuCapsuleCollider):
        _write_i32(buf, EntryType.CAPSULE_COLLIDER2)
        _write_bool(buf, col.is_trigger)
        _write_f32(buf, col.radius)
        _write_f32(buf, col.height)
        _write_i32(buf, col.direction)
        _write_vec3(buf, col.center)
    elif isinstance(col, MuMeshCollider):
        _write_i32(buf, EntryType.MESH_COLLIDER2)
        _write_bool(buf, col.is_trigger)
        _write_bool(buf, col.convex)
        _write_mesh(buf, col.mesh)
    else:
        raise TypeError(f"Unsupported collider type: {type(col)}")


def _write_object(buf: BinaryIO, obj: MuObject, *, is_root: bool, model: MuModel) -> None:
    _write_str(buf, obj.name)
    _write_vec3(buf, obj.position)
    _write_vec4(buf, obj.rotation)
    _write_vec3(buf, obj.scale)

    if obj.tag_and_layer is not None:
        _write_i32(buf, EntryType.TAG_AND_LAYER)
        _write_str(buf, obj.tag_and_layer.tag)
        _write_i32(buf, obj.tag_and_layer.layer)

    if obj.mesh is not None:
        _write_i32(buf, EntryType.MESH_FILTER)
        _write_mesh(buf, obj.mesh)

    if obj.renderer is not None:
        # PartReader.cs assigns `renderer.sharedMaterial = material` (singular),
        # so each MeshRenderer should reference at most one material index.
        if len(obj.renderer.materials) > 1:
            raise ValueError(
                f"Object {obj.name!r} renderer has {len(obj.renderer.materials)} materials; "
                "KSP PartReader only binds one material per MeshRenderer — split into child objects."
            )
        _write_i32(buf, EntryType.MESH_RENDERER)
        _write_bool(buf, obj.renderer.cast_shadows)
        _write_bool(buf, obj.renderer.receive_shadows)
        _write_i32(buf, len(obj.renderer.materials))
        for mat_idx in obj.renderer.materials:
            if mat_idx < 0 or mat_idx >= len(model.materials):
                raise ValueError(f"Material index {mat_idx} out of range (0..{len(model.materials) - 1})")
            _write_i32(buf, mat_idx)

    for col in obj.colliders:
        _write_collider(buf, col)

    if obj.animation is not None:
        _write_animation(buf, obj.animation)

    for child in obj.children:
        _write_i32(buf, EntryType.CHILD_TRANSFORM_START)
        _write_object(buf, child, is_root=False, model=model)

    if is_root:
        # Materials and Textures MUST be emitted inside the root object's stream
        # AFTER all MeshRenderers (so PartReader's matDummies and textureDummies
        # tables are already populated).
        if model.materials:
            _write_i32(buf, EntryType.MATERIALS)
            _write_i32(buf, len(model.materials))
            for mat in model.materials:
                _write_material4(buf, mat, len(model.textures))

        if model.textures:
            _write_i32(buf, EntryType.TEXTURES)
            _write_i32(buf, len(model.textures))
            for tex in model.textures:
                _write_str(buf, tex.name)
                _write_i32(buf, int(tex.tex_type))

    _write_i32(buf, EntryType.CHILD_TRANSFORM_END)


def _write_animation(buf: BinaryIO, anim: MuAnimation) -> None:
    _write_i32(buf, EntryType.ANIMATION)
    _write_i32(buf, len(anim.clips))
    for clip in anim.clips:
        _write_str(buf, clip.name)
        _write_vec3(buf, clip.bounds_center)
        _write_vec3(buf, clip.bounds_size)
        _write_i32(buf, int(clip.wrap_mode))
        _write_i32(buf, len(clip.curves))
        for curve in clip.curves:
            _write_str(buf, curve.path)
            _write_str(buf, curve.property)
            _write_i32(buf, int(curve.anim_type))
            _write_i32(buf, int(curve.pre_wrap_mode))
            _write_i32(buf, int(curve.post_wrap_mode))
            _write_i32(buf, len(curve.keys))
            for k in curve.keys:
                _write_f32(buf, k.time)
                _write_f32(buf, k.value)
                _write_f32(buf, k.in_tangent)
                _write_f32(buf, k.out_tangent)
                _write_i32(buf, k.tangent_mode)
    _write_str(buf, anim.default_clip)
    _write_bool(buf, anim.play_automatically)


def _write_material4(buf: BinaryIO, mat: MuMaterial, num_textures: int) -> None:
    _write_str(buf, mat.name)
    _write_str(buf, mat.shader)
    _write_i32(buf, len(mat.properties))
    for prop in mat.properties:
        _write_str(buf, prop.name)
        _write_i32(buf, int(prop.prop_type))
        if prop.prop_type in (ShaderPropertyType.COLOR, ShaderPropertyType.VECTOR):
            assert isinstance(prop.value, tuple) and len(prop.value) == 4
            _write_vec4(buf, prop.value)
        elif prop.prop_type in (ShaderPropertyType.FLOAT, ShaderPropertyType.RANGE):
            assert isinstance(prop.value, (int, float))
            _write_f32(buf, float(prop.value))
        elif prop.prop_type == ShaderPropertyType.TEX_ENV:
            assert isinstance(prop.value, MuTexEnv)
            if prop.value.index != -1 and not (0 <= prop.value.index < num_textures):
                raise ValueError(f"Texture index {prop.value.index} out of range (0..{num_textures - 1})")
            _write_i32(buf, prop.value.index)
            _write_vec2(buf, prop.value.scale)
            _write_vec2(buf, prop.value.offset)
        else:
            raise ValueError(f"Unknown shader property type: {prop.prop_type}")


def dumps_mu(model: MuModel) -> bytes:
    """Serialize a ``MuModel`` to KSP ``.mu`` binary bytes (format v4)."""
    buf = io.BytesIO()
    _write_i32(buf, MAGIC_MODEL_BINARY)
    _write_i32(buf, MU_VERSION)
    _write_str(buf, model.name)
    _write_object(buf, model.root, is_root=True, model=model)
    return buf.getvalue()


def write_mu(model: MuModel, path: str | Path) -> Path:
    """Write a ``MuModel`` to ``path``."""
    out = Path(path)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(dumps_mu(model))
    return out


# --- Reader (for verification, round-trip tests, and inspecting stock .mu) ----

def _read_mesh(buf: BinaryIO) -> MuMesh:
    start = EntryType(_read_i32(buf))
    if start != EntryType.MESH_START:
        raise ValueError(f"Expected MeshStart (13), got {start}")
    n_verts = _read_i32(buf)
    _n_submeshes = _read_i32(buf)
    mesh = MuMesh()

    while True:
        tag = EntryType(_read_i32(buf))
        if tag == EntryType.MESH_END:
            return mesh
        if tag == EntryType.MESH_VERTS:
            raw = struct.unpack(f"<{n_verts * 3}f", _read_exact(buf, n_verts * 12))
            mesh.verts = [(raw[i], raw[i + 1], raw[i + 2]) for i in range(0, len(raw), 3)]
        elif tag == EntryType.MESH_UV:
            raw = struct.unpack(f"<{n_verts * 2}f", _read_exact(buf, n_verts * 8))
            mesh.uvs = [(raw[i], raw[i + 1]) for i in range(0, len(raw), 2)]
        elif tag == EntryType.MESH_UV2:
            raw = struct.unpack(f"<{n_verts * 2}f", _read_exact(buf, n_verts * 8))
            mesh.uv2s = [(raw[i], raw[i + 1]) for i in range(0, len(raw), 2)]
        elif tag == EntryType.MESH_NORMALS:
            raw = struct.unpack(f"<{n_verts * 3}f", _read_exact(buf, n_verts * 12))
            mesh.normals = [(raw[i], raw[i + 1], raw[i + 2]) for i in range(0, len(raw), 3)]
        elif tag == EntryType.MESH_TANGENTS:
            raw = struct.unpack(f"<{n_verts * 4}f", _read_exact(buf, n_verts * 16))
            mesh.tangents = [(raw[i], raw[i + 1], raw[i + 2], raw[i + 3]) for i in range(0, len(raw), 4)]
        elif tag == EntryType.MESH_TRIANGLES:
            n_idx = _read_i32(buf)
            tris = list(struct.unpack(f"<{n_idx}i", _read_exact(buf, n_idx * 4)))
            mesh.submeshes.append(tris)
        elif tag == EntryType.MESH_VERTEX_COLORS:
            raw_b = _read_exact(buf, n_verts * 4)
            mesh.colors = [(raw_b[i], raw_b[i + 1], raw_b[i + 2], raw_b[i + 3]) for i in range(0, len(raw_b), 4)]
        elif tag == EntryType.MESH_BONE_WEIGHTS:
            # 4 * (i32 + f32) = 32 bytes per vert
            _read_exact(buf, n_verts * 32)
        elif tag == EntryType.MESH_BIND_POSES:
            n_poses = _read_i32(buf)
            _read_exact(buf, n_poses * 64)
        else:
            raise ValueError(f"Unknown mesh entry type: {tag}")


def _read_material_tex(buf: BinaryIO) -> MuTexEnv:
    idx = _read_i32(buf)
    scale = _read_vec2(buf)
    offset = _read_vec2(buf)
    return MuTexEnv(index=idx, scale=scale, offset=offset)


def _read_material_legacy(buf: BinaryIO) -> MuMaterial:
    name = _read_str(buf)
    st = LegacyShaderType(_read_i32(buf))
    props: list[MuShaderProperty] = []

    def add_tex(pname: str) -> None:
        props.append(MuShaderProperty(pname, ShaderPropertyType.TEX_ENV, _read_material_tex(buf)))

    def add_col(pname: str) -> None:
        props.append(MuShaderProperty(pname, ShaderPropertyType.COLOR, _read_vec4(buf)))

    def add_flt(pname: str) -> None:
        props.append(MuShaderProperty(pname, ShaderPropertyType.FLOAT, _read_f32(buf)))

    shader_names = {
        LegacyShaderType.SPECULAR: "KSP/Specular",
        LegacyShaderType.BUMPED: "KSP/Bumped",
        LegacyShaderType.BUMPED_SPECULAR: "KSP/Bumped Specular",
        LegacyShaderType.EMISSIVE: "KSP/Emissive/Diffuse",
        LegacyShaderType.EMISSIVE_SPECULAR: "KSP/Emissive/Specular",
        LegacyShaderType.EMISSIVE_BUMPED_SPECULAR: "KSP/Emissive/Bumped Specular",
        LegacyShaderType.ALPHA_CUTOUT: "KSP/Alpha/Cutoff",
        LegacyShaderType.ALPHA_CUTOUT_BUMPED: "KSP/Alpha/Cutoff Bumped",
        LegacyShaderType.ALPHA: "KSP/Alpha/Translucent",
        LegacyShaderType.ALPHA_SPECULAR: "KSP/Alpha/Translucent Specular",
        LegacyShaderType.ALPHA_UNLIT: "KSP/Alpha/Unlit Transparent",
        LegacyShaderType.UNLIT: "KSP/Unlit",
        LegacyShaderType.PARTICLE_ALPHA: "KSP/Particles/Alpha Blended",
        LegacyShaderType.PARTICLE_ADDITIVE: "KSP/Particles/Additive",
        LegacyShaderType.BUMPED_SPECULAR_MAP: "KSP/Bumped Specular (Mapped)",
    }
    shader = shader_names.get(st, "KSP/Diffuse")

    if st == LegacyShaderType.SPECULAR:
        add_tex("_MainTex"); add_col("_SpecColor"); add_flt("_Shininess")
    elif st == LegacyShaderType.BUMPED:
        add_tex("_MainTex"); add_tex("_BumpMap")
    elif st == LegacyShaderType.BUMPED_SPECULAR:
        add_tex("_MainTex"); add_tex("_BumpMap"); add_col("_SpecColor"); add_flt("_Shininess")
    elif st == LegacyShaderType.EMISSIVE:
        add_tex("_MainTex"); add_tex("_Emissive"); add_col("_EmissiveColor")
    elif st == LegacyShaderType.EMISSIVE_SPECULAR:
        add_tex("_MainTex"); add_col("_SpecColor"); add_flt("_Shininess"); add_tex("_Emissive"); add_col("_EmissiveColor")
    elif st == LegacyShaderType.EMISSIVE_BUMPED_SPECULAR:
        add_tex("_MainTex"); add_tex("_BumpMap"); add_col("_SpecColor"); add_flt("_Shininess"); add_tex("_Emissive"); add_col("_EmissiveColor")
    elif st == LegacyShaderType.ALPHA_CUTOUT:
        add_tex("_MainTex"); add_flt("_Cutoff")
    elif st == LegacyShaderType.ALPHA_CUTOUT_BUMPED:
        add_tex("_MainTex"); add_tex("_BumpMap"); add_flt("_Cutoff")
    elif st == LegacyShaderType.ALPHA:
        add_tex("_MainTex")
    elif st == LegacyShaderType.ALPHA_SPECULAR:
        add_tex("_MainTex"); add_flt("_Gloss"); add_col("_SpecColor"); add_flt("_Shininess")
    elif st in (LegacyShaderType.ALPHA_UNLIT, LegacyShaderType.UNLIT):
        add_tex("_MainTex"); add_col("_Color")
    elif st in (LegacyShaderType.PARTICLE_ALPHA, LegacyShaderType.PARTICLE_ADDITIVE):
        add_tex("_MainTex"); add_col("_Color"); add_flt("_InvFade")
    elif st == LegacyShaderType.BUMPED_SPECULAR_MAP:
        add_tex("_MainTex"); add_tex("_BumpMap"); add_tex("_SpecMap"); add_flt("_SpecTint"); add_flt("_Shininess")
    else:
        add_tex("_MainTex")

    return MuMaterial(name=name, shader=shader, properties=props)


def _read_material4(buf: BinaryIO) -> MuMaterial:
    name = _read_str(buf)
    shader = _read_str(buf)
    n_props = _read_i32(buf)
    props: list[MuShaderProperty] = []
    for _ in range(n_props):
        pname = _read_str(buf)
        ptype = ShaderPropertyType(_read_i32(buf))
        if ptype in (ShaderPropertyType.COLOR, ShaderPropertyType.VECTOR):
            val: Color | Vec4 | float | MuTexEnv = _read_vec4(buf)
        elif ptype in (ShaderPropertyType.FLOAT, ShaderPropertyType.RANGE):
            val = _read_f32(buf)
        elif ptype == ShaderPropertyType.TEX_ENV:
            val = _read_material_tex(buf)
        else:
            raise ValueError(f"Unknown ShaderPropertyType: {ptype}")
        props.append(MuShaderProperty(pname, ptype, val))
    return MuMaterial(name=name, shader=shader, properties=props)


def _read_animation(buf: BinaryIO) -> MuAnimation:
    n_clips = _read_i32(buf)
    clips: list[MuAnimationClip] = []
    for _ in range(n_clips):
        clip_name = _read_str(buf)
        b_center = _read_vec3(buf)
        b_size = _read_vec3(buf)
        wrap_mode = WrapMode(_read_i32(buf))
        n_curves = _read_i32(buf)
        curves: list[MuAnimationCurve] = []
        for _ in range(n_curves):
            path = _read_str(buf)
            prop = _read_str(buf)
            anim_type = AnimationType(_read_i32(buf))
            pre_wrap = WrapMode(_read_i32(buf))
            post_wrap = WrapMode(_read_i32(buf))
            n_keys = _read_i32(buf)
            keys: list[MuKeyframe] = []
            for _ in range(n_keys):
                t = _read_f32(buf)
                val = _read_f32(buf)
                in_t = _read_f32(buf)
                out_t = _read_f32(buf)
                mode = _read_i32(buf)
                keys.append(MuKeyframe(time=t, value=val, in_tangent=in_t, out_tangent=out_t, tangent_mode=mode))
            curves.append(
                MuAnimationCurve(
                    path=path,
                    property=prop,
                    anim_type=anim_type,
                    pre_wrap_mode=pre_wrap,
                    post_wrap_mode=post_wrap,
                    keys=keys,
                )
            )
        clips.append(
            MuAnimationClip(
                name=clip_name,
                curves=curves,
                bounds_center=b_center,
                bounds_size=b_size,
                wrap_mode=wrap_mode,
            )
        )
    default_clip = _read_str(buf)
    play_auto = _read_bool(buf)
    return MuAnimation(clips=clips, default_clip=default_clip, play_automatically=play_auto)


def _read_object(
    buf: BinaryIO,
    version: int,
    end_pos: int,
    materials_out: list[MuMaterial],
    textures_out: list[MuTexture],
) -> MuObject:
    name = _read_str(buf)
    pos = _read_vec3(buf)
    rot = _read_vec4(buf)
    scale = _read_vec3(buf)
    obj = MuObject(name=name, position=pos, rotation=rot, scale=scale)

    while buf.tell() < end_pos:
        raw_tag = _read_i32(buf)
        try:
            tag = EntryType(raw_tag)
        except ValueError:
            # PartReader.cs ignores unknown EntryType integers in its switch
            # (some early v1 stock .mu files contain stray 4-byte padding).
            continue
        if tag == EntryType.CHILD_TRANSFORM_START:
            obj.children.append(_read_object(buf, version, end_pos, materials_out, textures_out))
        elif tag == EntryType.CHILD_TRANSFORM_END:
            return obj
        elif tag == EntryType.TAG_AND_LAYER:
            obj.tag_and_layer = MuTagAndLayer(tag=_read_str(buf), layer=_read_i32(buf))
        elif tag == EntryType.MESH_FILTER:
            obj.mesh = _read_mesh(buf)
        elif tag == EntryType.MESH_RENDERER:
            cast = _read_bool(buf) if version >= 1 else True
            recv = _read_bool(buf) if version >= 1 else True
            n_mats = _read_i32(buf)
            mats = [_read_i32(buf) for _ in range(n_mats)]
            obj.renderer = MuRenderer(materials=mats, cast_shadows=cast, receive_shadows=recv)
        elif tag == EntryType.SKINNED_MESH_RENDERER:
            n_mats = _read_i32(buf)
            mats = [_read_i32(buf) for _ in range(n_mats)]
            _read_exact(buf, 24)  # localBounds
            _read_i32(buf)  # quality
            _read_bool(buf)  # updateWhenOffscreen
            n_bones = _read_i32(buf)
            for _ in range(n_bones):
                _read_str(buf)
            obj.mesh = _read_mesh(buf)
            obj.renderer = MuRenderer(materials=mats)
        elif tag == EntryType.MESH_COLLIDER:
            convex = _read_bool(buf)
            obj.colliders.append(MuMeshCollider(mesh=_read_mesh(buf), convex=convex))
        elif tag == EntryType.MESH_COLLIDER2:
            is_trigger = _read_bool(buf)
            convex = _read_bool(buf)
            obj.colliders.append(MuMeshCollider(mesh=_read_mesh(buf), convex=convex, is_trigger=is_trigger))
        elif tag == EntryType.BOX_COLLIDER:
            size = _read_vec3(buf)
            center = _read_vec3(buf)
            obj.colliders.append(MuBoxCollider(size=size, center=center))
        elif tag == EntryType.BOX_COLLIDER2:
            is_trigger = _read_bool(buf)
            size = _read_vec3(buf)
            center = _read_vec3(buf)
            obj.colliders.append(MuBoxCollider(size=size, center=center, is_trigger=is_trigger))
        elif tag == EntryType.SPHERE_COLLIDER:
            radius = _read_f32(buf)
            center = _read_vec3(buf)
            obj.colliders.append(MuSphereCollider(radius=radius, center=center))
        elif tag == EntryType.SPHERE_COLLIDER2:
            is_trigger = _read_bool(buf)
            radius = _read_f32(buf)
            center = _read_vec3(buf)
            obj.colliders.append(MuSphereCollider(radius=radius, center=center, is_trigger=is_trigger))
        elif tag == EntryType.CAPSULE_COLLIDER:
            radius = _read_f32(buf)
            direction = _read_i32(buf)
            center = _read_vec3(buf)
            obj.colliders.append(MuCapsuleCollider(radius=radius, height=0.0, direction=direction, center=center))
        elif tag == EntryType.CAPSULE_COLLIDER2:
            is_trigger = _read_bool(buf)
            radius = _read_f32(buf)
            height = _read_f32(buf)
            direction = _read_i32(buf)
            center = _read_vec3(buf)
            obj.colliders.append(
                MuCapsuleCollider(radius=radius, height=height, direction=direction, center=center, is_trigger=is_trigger)
            )
        elif tag == EntryType.MATERIALS:
            n_mats = _read_i32(buf)
            for _ in range(n_mats):
                materials_out.append(_read_material4(buf) if version >= 4 else _read_material_legacy(buf))
        elif tag == EntryType.TEXTURES:
            n_tex = _read_i32(buf)
            for _ in range(n_tex):
                tname = _read_str(buf)
                ttype = TextureType(_read_i32(buf))
                textures_out.append(MuTexture(name=tname, tex_type=ttype))
        elif tag == EntryType.ANIMATION:
            obj.animation = _read_animation(buf)
        elif tag == EntryType.LIGHT:
            _read_exact(buf, 4 + 4 + 4 + 16 + 4 + (4 if version > 1 else 0))
        elif tag == EntryType.CAMERA:
            _read_exact(buf, 4 + 16 + 4 + 1 + 16)
        else:
            raise ValueError(f"Unsupported .mu entry type while reading: {tag}")

    return obj


def loads_mu(data: bytes) -> MuModel:
    """Parse KSP ``.mu`` binary bytes into a ``MuModel``."""
    buf = io.BytesIO(data)
    end_pos = len(data)
    magic = _read_i32(buf)
    if magic != MAGIC_MODEL_BINARY:
        raise ValueError(f"Invalid .mu magic {magic} (expected {MAGIC_MODEL_BINARY})")
    version = _read_i32(buf)
    name = _read_str(buf)
    materials: list[MuMaterial] = []
    textures: list[MuTexture] = []
    root = _read_object(buf, version, end_pos, materials, textures)
    return MuModel(name=name, root=root, materials=materials, textures=textures, version=version)


def read_mu(path: str | Path) -> MuModel:
    """Read and parse a KSP ``.mu`` file."""
    return loads_mu(Path(path).read_bytes())


# --- Inspection helper --------------------------------------------------------

def summarize_mu(model: MuModel) -> str:
    """Return a human-readable summary of a parsed ``MuModel``."""
    lines = [
        f"MuModel(name={model.name!r}, version={model.version}, "
        f"materials={len(model.materials)}, textures={len(model.textures)})"
    ]

    def walk(obj: MuObject, depth: int) -> None:
        indent = "  " * depth
        parts = [f"{indent}- {obj.name!r}"]
        if obj.mesh is not None:
            n_tris = sum(len(s) // 3 for s in obj.mesh.submeshes)
            parts.append(f"mesh({len(obj.mesh.verts)}v, {n_tris}t)")
        if obj.renderer is not None:
            parts.append(f"mats={obj.renderer.materials}")
        if obj.colliders:
            col_names = [type(c).__name__.removeprefix("Mu") for c in obj.colliders]
            parts.append(f"colliders={col_names}")
        if obj.animation is not None:
            clip_names = [c.name for c in obj.animation.clips]
            parts.append(f"anim={clip_names}")
        if obj.tag_and_layer is not None:
            parts.append(f"layer={obj.tag_and_layer.layer}")
        lines.append(" ".join(parts))
        for ch in obj.children:
            walk(ch, depth + 1)

    walk(model.root, 1)
    for i, m in enumerate(model.materials):
        lines.append(f"  material[{i}]: {m.name!r} shader={m.shader!r} ({len(m.properties)} props)")
    for i, t in enumerate(model.textures):
        lines.append(f"  texture[{i}]: {t.name!r} type={t.tex_type.name}")
    return "\n".join(lines)
