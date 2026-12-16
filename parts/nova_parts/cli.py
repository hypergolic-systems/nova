"""CLI for building, inspecting, and exporting Nova KSP parts."""

from __future__ import annotations

import argparse
import importlib
import pkgutil
import sys
from pathlib import Path
from typing import Callable

from build123d import Compound, export_stl

from .mu import read_mu, summarize_mu
from .part import KspPart, build_part

DEFAULT_OUT = Path(__file__).resolve().parent.parent / "build"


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


def _cmd_list(_args: argparse.Namespace) -> int:
    registry = discover_parts()
    for name in sorted(registry):
        print(name)
    return 0


def _cmd_build(args: argparse.Namespace) -> int:
    registry = discover_parts()
    if args.parts:
        unknown = [p for p in args.parts if p not in registry]
        if unknown:
            print(f"error: unknown part(s): {', '.join(unknown)}", file=sys.stderr)
            print(f"available: {', '.join(sorted(registry))}", file=sys.stderr)
            return 2
        names = args.parts
    else:
        names = sorted(registry)

    out_root = Path(args.out)
    for name in names:
        spec = registry[name]()
        built = build_part(spec, out_root)
        sx, sy, sz = built.bounds_size
        print(
            f"Built {built.name} -> {built.out_dir} "
            f"({built.vertex_count} verts, {built.triangle_count} tris, "
            f"{built.collider_count} colliders, {sx:.3f}x{sy:.3f}x{sz:.3f} m)"
        )
    return 0


def _cmd_inspect(args: argparse.Namespace) -> int:
    model = read_mu(args.file)
    print(summarize_mu(model))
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


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="nova-parts", description="Nova build123d -> KSP part pipeline")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_list = sub.add_parser("list", help="List available part definitions")
    p_list.set_defaults(func=_cmd_list)

    p_build = sub.add_parser("build", help="Build KSP .mu, textures, and .cfg for parts")
    p_build.add_argument("parts", nargs="*", help="Part names to build (default: all)")
    p_build.add_argument("-o", "--out", default=str(DEFAULT_OUT), help=f"Output root directory (default: {DEFAULT_OUT})")
    p_build.set_defaults(func=_cmd_build)

    p_inspect = sub.add_parser("inspect", help="Inspect a KSP .mu model file")
    p_inspect.add_argument("file", help="Path to .mu file")
    p_inspect.set_defaults(func=_cmd_inspect)

    p_stl = sub.add_parser("export-stl", help="Export a part's visual geometry as STL for CAD viewing")
    p_stl.add_argument("part", help="Part name")
    p_stl.add_argument("-o", "--output", required=True, help="Output .stl path")
    p_stl.set_defaults(func=_cmd_export_stl)

    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
