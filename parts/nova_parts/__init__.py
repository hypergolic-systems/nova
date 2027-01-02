"""Nova build123d -> KSP part pipeline."""

from . import animate, atlas, bake, dds, export_glb, materials, primitives
from .animate import AnimationClipSpec, AnimationSpec, rotation_curves, translation_curves
from .atlas import AtlasResult, unwrap_atlas
from .bake import BakeSpec, BakedMaps, bake_atlas_maps
from .dds import DdsHeaderInfo, inspect_dds, write_dds
from .drag_cube import DragCube, compute_drag_cube
from .export_glb import export_part_glb
from .mu import MuModel, read_mu, summarize_mu, write_mu
from .part import (
    AttachNode,
    BoxColliderSpec,
    BuiltPart,
    CapsuleColliderSpec,
    FlagDecalSpec,
    KspPart,
    MaterialSpec,
    MeshColliderSpec,
    MeshPart,
    SphereColliderSpec,
    TransformSpec,
    VariantSpec,
    build_part,
    model_only,
    split_faces_by_material,
)
from .render import render_part_preview
from .tessellate import UVProjection, cad_to_unity_dir, cad_to_unity_point, tessellate_shape
from .textures import TextureSpec

__all__ = [
    "AnimationClipSpec",
    "AnimationSpec",
    "AtlasResult",
    "AttachNode",
    "BakeSpec",
    "BakedMaps",
    "BoxColliderSpec",
    "BuiltPart",
    "CapsuleColliderSpec",
    "DdsHeaderInfo",
    "DragCube",
    "FlagDecalSpec",
    "KspPart",
    "MaterialSpec",
    "MeshColliderSpec",
    "MeshPart",
    "MuModel",
    "SphereColliderSpec",
    "TextureSpec",
    "TransformSpec",
    "UVProjection",
    "VariantSpec",
    "animate",
    "atlas",
    "bake",
    "bake_atlas_maps",
    "build_part",
    "cad_to_unity_dir",
    "cad_to_unity_point",
    "compute_drag_cube",
    "dds",
    "export_glb",
    "export_part_glb",
    "inspect_dds",
    "materials",
    "model_only",
    "primitives",
    "read_mu",
    "render_part_preview",
    "rotation_curves",
    "split_faces_by_material",
    "summarize_mu",
    "tessellate_shape",
    "translation_curves",
    "unwrap_atlas",
    "write_dds",
    "write_mu",
]
