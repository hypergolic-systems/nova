"""CLI for building, inspecting, preview-rendering, and exporting Nova KSP parts."""

from __future__ import annotations

import argparse
import hashlib
import importlib
import inspect
import json
import pkgutil
import sys
from pathlib import Path
from typing import Callable

from build123d import Compound, export_stl

from .export_glb import export_part_glb
from .mu import read_mu, summarize_mu
from .part import KspPart, build_part
from .render import render_part_preview

DEFAULT_OUT = Path(__file__).resolve().parent.parent / "build"
MANIFEST_NAME = ".manifest.json"


def discover_parts() -> dict[str, Callable[[], KspPart]]:
    """Discover all ``PARTS`` builders declared by modules in ``defs/``."""
    import defs

    registry: dict[str, Callable[[], KspPart]] = {}
    for mod_info in sorted(pkgutil.iter_modules(defs.__path__), key=lambda m: m.name):
        if mod_info.name.startswith("_"):
            continue
        mod = importlib.import_module(f"defs.{mod_info.name}")
        builders = getattr(mod, "PARTS", None)
        if not isinstance(builders, dict):
            continue
        for name, fn in builders.items():
            if name in registry:
                raise ValueError(f"Duplicate part builder name {name!r} in defs.{mod_info.name}")
            registry[name] = fn
    return registry


def _hash_part_inputs(name: str, fn: Callable[[], KspPart], texture_format: str) -> str:
    """Hash ``nova_parts/*.py`` + the part's defining module and Nova definition + build options for caching."""
    h = hashlib.sha256()
    h.update(f"fmt={texture_format}\n".encode("utf-8"))
    pkg_dir = Path(__file__).resolve().parent
    for py_file in sorted(pkg_dir.glob("*.py")):
        h.update(py_file.name.encode("utf-8"))
        h.update(py_file.read_bytes())
    src_file = inspect.getsourcefile(fn)
    if src_file is not None:
        p = Path(src_file)
        h.update(p.name.encode("utf-8"))
        h.update(p.read_bytes())
    definition = pkg_dir.parents[1] / "data/Parts/Nova" / f"{name}.toml"
    if definition.is_file():
        h.update(definition.read_bytes())
    return h.hexdigest()


def _load_manifest(out_root: Path) -> dict[str, dict[str, object]]:
    mpath = out_root / MANIFEST_NAME
    if not mpath.is_file():
        return {}
    try:
        data = json.loads(mpath.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except (OSError, json.JSONDecodeError):
        return {}


def _save_manifest(out_root: Path, manifest: dict[str, dict[str, object]]) -> None:
    out_root.mkdir(parents=True, exist_ok=True)
    (out_root / MANIFEST_NAME).write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def _outputs_present(out_root: Path, entry: dict[str, object]) -> bool:
    files = entry.get("files")
    if not isinstance(files, list) or not files:
        return False
    return all((out_root / str(rel)).is_file() for rel in files)


def _cmd_list(_args: argparse.Namespace) -> int:
    registry = discover_parts()
    for name in sorted(registry):
        print(name)
    return 0


def _cmd_build(args: argparse.Namespace) -> int:
    registry = discover_parts()
    building_all = not args.parts
    if args.parts:
        unknown = [p for p in args.parts if p not in registry]
        if unknown:
            print(f"error: unknown part(s): {', '.join(unknown)}", file=sys.stderr)
            print(f"available: {', '.join(sorted(registry))}", file=sys.stderr)
            return 2
        names = args.parts
    else:
        names = sorted(registry)

    tex_fmt = "dds" if args.dds else args.texture_format
    out_root = Path(args.out)
    manifest = {} if args.force else _load_manifest(out_root)
    new_manifest: dict[str, dict[str, object]] = dict(manifest)

    rebuilt = 0
    cached = 0
    for name in names:
        fn = registry[name]
        digest = _hash_part_inputs(name, fn, tex_fmt)
        prev = manifest.get(name)
        if not args.force and isinstance(prev, dict) and prev.get("hash") == digest and _outputs_present(out_root, prev):
            cached += 1
            print(f"Cached {name} (unchanged)")
            continue

        spec = fn()
        built = build_part(spec, out_root, texture_format=tex_fmt)
        rel_files = sorted(
            {
                *([str(built.cfg_path.relative_to(out_root))] if built.cfg_path else []),
                str(built.mu_path.relative_to(out_root)),
                *(str(p.relative_to(out_root)) for p in built.texture_paths),
            }
        )
        new_manifest[name] = {"hash": digest, "files": rel_files}
        rebuilt += 1
        sx, sy, sz = built.bounds_size
        print(
            f"Built {built.name} -> {built.cfg_path or built.mu_path} "
            f"({built.vertex_count} verts, {built.triangle_count} tris, "
            f"{built.collider_count} colliders, {sx:.3f}x{sy:.3f}x{sz:.3f} m, tex={tex_fmt})"
        )

    if building_all:
        for stale_name in set(new_manifest) - set(names):
            new_manifest.pop(stale_name, None)
        keep_files = {
            f
            for entry in new_manifest.values()
            for f in (entry.get("files") if isinstance(entry.get("files"), list) else [])
        }
        if out_root.is_dir():
            for existing in list(out_root.rglob("*")):
                if existing.is_file() and existing.name != MANIFEST_NAME:
                    rel = str(existing.relative_to(out_root))
                    if rel not in keep_files:
                        existing.unlink()

    _save_manifest(out_root, new_manifest)
    if cached and not rebuilt:
        print(f"All {cached} part(s) up to date.")
    return 0


def _cmd_inspect(args: argparse.Namespace) -> int:
    model = read_mu(args.file)
    print(summarize_mu(model))
    return 0


def _cmd_render(args: argparse.Namespace) -> int:
    registry = discover_parts()
    if args.part not in registry:
        print(f"error: unknown part {args.part!r} (available: {', '.join(sorted(registry))})", file=sys.stderr)
        return 2
    spec = registry[args.part]()
    out = render_part_preview(spec, args.output)
    print(f"Rendered {args.part} preview -> {out}")
    return 0


def _cmd_export_stl(args: argparse.Namespace) -> int:
    registry = discover_parts()
    if args.part not in registry:
        print(f"error: unknown part {args.part!r} (available: {', '.join(sorted(registry))})", file=sys.stderr)
        return 2
    spec = registry[args.part]()
    combined = Compound(children=[mp.shape for mp in spec.meshes])
    out = Path(args.output)
    out.parent.mkdir(parents=True, exist_ok=True)
    export_stl(combined, str(out))
    print(f"Exported {args.part} STL -> {out}")
    return 0


def _cmd_export_glb(args: argparse.Namespace) -> int:
    registry = discover_parts()
    if args.part not in registry:
        print(f"error: unknown part {args.part!r} (available: {', '.join(sorted(registry))})", file=sys.stderr)
        return 2
    spec = registry[args.part]()
    out = export_part_glb(spec, args.output, unwrap=args.unwrap, atlas_resolution=args.resolution)
    print(f"Exported {args.part} glTF (.glb) -> {out}" + (" (xatlas unwrapped)" if args.unwrap else ""))
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="nova-parts", description="Nova build123d -> KSP part pipeline")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_list = sub.add_parser("list", help="List available part definitions")
    p_list.set_defaults(func=_cmd_list)

    p_build = sub.add_parser("build", help="Build KSP .mu, textures, and .cfg for parts")
    p_build.add_argument("parts", nargs="*", help="Part names to build (default: all)")
    p_build.add_argument("-o", "--out", default=str(DEFAULT_OUT), help=f"Output root directory (default: {DEFAULT_OUT})")
    p_build.add_argument("-f", "--force", action="store_true", help="Rebuild even if inputs are unchanged")
    p_build.add_argument("--texture-format", choices=("png", "dds"), default="png", help="Output texture format (default: png)")
    p_build.add_argument("--dds", action="store_true", help="Shorthand for --texture-format dds (DXT5 / DXT5nm)")
    p_build.set_defaults(func=_cmd_build)

    p_inspect = sub.add_parser("inspect", help="Inspect a KSP .mu model file")
    p_inspect.add_argument("file", help="Path to .mu file")
    p_inspect.set_defaults(func=_cmd_inspect)

    p_render = sub.add_parser("render", help="Render a 2x2 shaded preview sheet PNG (no KSP needed)")
    p_render.add_argument("part", help="Part name")
    p_render.add_argument("-o", "--output", required=True, help="Output .png path")
    p_render.set_defaults(func=_cmd_render)

    p_stl = sub.add_parser("export-stl", help="Export a part's visual geometry as STL for CAD viewing")
    p_stl.add_argument("part", help="Part name")
    p_stl.add_argument("-o", "--output", required=True, help="Output .stl path")
    p_stl.set_defaults(func=_cmd_export_stl)

    p_glb = sub.add_parser("export-glb", help="Export a part as glTF 2.0 (.glb) for Blender / Substance painting")
    p_glb.add_argument("part", help="Part name")
    p_glb.add_argument("-o", "--output", required=True, help="Output .glb path")
    p_glb.add_argument("--unwrap", action="store_true", help="Unwrap combined non-overlapping UV atlas with xatlas")
    p_glb.add_argument("--resolution", type=int, default=1024, help="Atlas resolution when --unwrap is set")
    p_glb.set_defaults(func=_cmd_export_glb)

    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
