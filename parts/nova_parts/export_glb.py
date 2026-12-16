"""Export a ``KspPart`` to standard glTF 2.0 binary (``.glb``) for Blender / Substance painting.

Allows authoring geometry parametrically in build123d, optionally unwrapping a
non-overlapping UV atlas with ``xatlas`` (``unwrap=True``), painting bespoke
textures in Blender / Substance Painter / ArmorPaint, and referencing the
painted PNG/DDS maps back in ``MaterialSpec(texture=Path(...))``.
"""

from __future__ import annotations

from pathlib import Path

import numpy as np
import pygltflib

from .atlas import unwrap_atlas
from .mu import MuMesh
from .part import KspPart, MaterialSpec, MeshPart
from .tessellate import tessellate_shape
from .textures import TextureSpec


def _unity_to_gltf_mesh(mesh: MuMesh) -> tuple[np.ndarray, np.ndarray, np.ndarray, np.ndarray]:
    """Convert Unity left-handed Y-up ``MuMesh`` to glTF right-handed Y-up arrays.

    Unity (X, Y, Z) -> glTF (X, Y, -Z) flips handedness (det = -1), so we swap
    each triangle's last two indices to restore glTF CCW front-face winding.
    """
    v = np.asarray(mesh.verts, dtype=np.float32).copy()
    v[:, 2] *= -1.0
    n = np.asarray(mesh.normals, dtype=np.float32).copy()
    n[:, 2] *= -1.0
    if mesh.uvs:
        uv = np.asarray(mesh.uvs, dtype=np.float32).copy()
        # glTF UV origin is top-left (V flipped relative to Unity bottom-left)
        uv[:, 1] = 1.0 - uv[:, 1]
    else:
        uv = np.zeros((len(v), 2), dtype=np.float32)

    tris = np.vstack([np.asarray(s, dtype=np.uint32).reshape(-1, 3) for s in mesh.submeshes if s])
    tris = tris[:, [0, 2, 1]].reshape(-1).astype(np.uint32)
    return v, n, uv, tris


def _mat_base_color(mat: MaterialSpec) -> list[float]:
    if isinstance(mat.texture, TextureSpec):
        r, g, b = mat.texture.base_rgb
        return [r / 255.0 * mat.color[0], g / 255.0 * mat.color[1], b / 255.0 * mat.color[2], 1.0]
    return [float(mat.color[0]), float(mat.color[1]), float(mat.color[2]), 1.0]


def export_part_glb(
    part: KspPart,
    out_path: str | Path,
    *,
    unwrap: bool = False,
    atlas_resolution: int = 1024,
) -> Path:
    """Export ``part`` visual geometry with normals, UVs, and named materials as ``.glb``."""
    items: list[tuple[str, MuMesh, MaterialSpec]] = []
    for mp in part.meshes:
        m = tessellate_shape(
            mp.shape,
            linear_deflection=mp.linear_deflection,
            angular_deflection=mp.angular_deflection,
            scale=part.cad_scale,
            uv_scale=mp.uv_scale,
            uv_projection=mp.uv_projection,
            uv_cylindrical_tiles=mp.uv_cylindrical_tiles,
        )
        items.append((mp.name, m, mp.material))

    if unwrap and items:
        atlas_res = unwrap_atlas(
            [(m, idx) for idx, (_, m, _) in enumerate(items)],
            resolution=atlas_resolution,
            include_tangents=False,
        )
        items = [(part.name, atlas_res.mesh, items[0][2])]

    blob = bytearray()
    buffer_views: list[pygltflib.BufferView] = []
    accessors: list[pygltflib.Accessor] = []
    materials: list[pygltflib.Material] = []
    mat_index: dict[str, int] = {}
    gltf_meshes: list[pygltflib.Mesh] = []
    nodes: list[pygltflib.Node] = []

    def append_bytes(raw: bytes, target: int) -> int:
        # Align buffer views to 4 bytes per glTF 2.0 spec
        while len(blob) % 4 != 0:
            blob.append(0)
        offset = len(blob)
        blob.extend(raw)
        bv_idx = len(buffer_views)
        buffer_views.append(
            pygltflib.BufferView(buffer=0, byteOffset=offset, byteLength=len(raw), target=target)
        )
        return bv_idx

    for obj_name, mu_mesh, mat_spec in items:
        if mat_spec.name not in mat_index:
            mat_index[mat_spec.name] = len(materials)
            materials.append(
                pygltflib.Material(
                    name=mat_spec.name,
                    pbrMetallicRoughness=pygltflib.PbrMetallicRoughness(
                        baseColorFactor=_mat_base_color(mat_spec),
                        metallicFactor=0.5,
                        roughnessFactor=max(0.1, 1.0 - mat_spec.shininess),
                    ),
                )
            )
        m_idx = mat_index[mat_spec.name]

        v, n, uv, idx = _unity_to_gltf_mesh(mu_mesh)
        bv_pos = append_bytes(v.tobytes(), pygltflib.ARRAY_BUFFER)
        bv_nrm = append_bytes(n.tobytes(), pygltflib.ARRAY_BUFFER)
        bv_uv = append_bytes(uv.tobytes(), pygltflib.ARRAY_BUFFER)
        bv_idx = append_bytes(idx.tobytes(), pygltflib.ELEMENT_ARRAY_BUFFER)

        acc_pos = len(accessors)
        accessors.append(
            pygltflib.Accessor(
                bufferView=bv_pos,
                componentType=pygltflib.FLOAT,
                count=len(v),
                type=pygltflib.VEC3,
                min=[float(x) for x in v.min(axis=0)],
                max=[float(x) for x in v.max(axis=0)],
            )
        )
        acc_nrm = len(accessors)
        accessors.append(
            pygltflib.Accessor(
                bufferView=bv_nrm,
                componentType=pygltflib.FLOAT,
                count=len(n),
                type=pygltflib.VEC3,
            )
        )
        acc_uv = len(accessors)
        accessors.append(
            pygltflib.Accessor(
                bufferView=bv_uv,
                componentType=pygltflib.FLOAT,
                count=len(uv),
                type=pygltflib.VEC2,
            )
        )
        acc_idx = len(accessors)
        accessors.append(
            pygltflib.Accessor(
                bufferView=bv_idx,
                componentType=pygltflib.UNSIGNED_INT,
                count=len(idx),
                type=pygltflib.SCALAR,
                min=[int(idx.min())],
                max=[int(idx.max())],
            )
        )

        mesh_idx = len(gltf_meshes)
        gltf_meshes.append(
            pygltflib.Mesh(
                name=obj_name,
                primitives=[
                    pygltflib.Primitive(
                        attributes=pygltflib.Attributes(
                            POSITION=acc_pos,
                            NORMAL=acc_nrm,
                            TEXCOORD_0=acc_uv,
                        ),
                        indices=acc_idx,
                        material=m_idx,
                    )
                ],
            )
        )
        nodes.append(pygltflib.Node(name=obj_name, mesh=mesh_idx))

    gltf = pygltflib.GLTF2(
        scene=0,
        scenes=[pygltflib.Scene(name=part.name, nodes=list(range(len(nodes))))],
        nodes=nodes,
        meshes=gltf_meshes,
        materials=materials,
        accessors=accessors,
        bufferViews=buffer_views,
        buffers=[pygltflib.Buffer(byteLength=len(blob))],
    )
    gltf.set_binary_blob(bytes(blob))

    out = Path(out_path)
    out.parent.mkdir(parents=True, exist_ok=True)
    gltf.save_binary(str(out))
    return out
