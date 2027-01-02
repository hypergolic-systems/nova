"""Nova's own parts whose ``PART`` configs are hand-written (``parts/<name>/``): model, config and definition agree."""

from __future__ import annotations

import re
from pathlib import Path

import numpy as np
import pytest

from defs.payload import default_shape
from nova_parts import build_part, read_mu
from nova_parts.cli import discover_parts

REPO = Path(__file__).resolve().parents[2]
STATIC = {name: fn for name, fn in discover_parts().items() if fn().static_cfg}


def _config(name: str) -> str:
    return (REPO / "parts" / name / f"{name}.cfg").read_text(encoding="utf-8")


def _nodes(cfg: str) -> dict[str, tuple[float, ...]]:
    lines = re.findall(r"^\s*(node_\w+)\s*=\s*(.+)$", cfg, re.MULTILINE)
    return {key: tuple(float(v) for v in values.split(","))[:6] for key, values in lines}


def test_every_handwritten_config_loads_a_model_built_here() -> None:
    configs = {p.stem for p in (REPO / "parts").glob("*/*.cfg") if p.parent.name == p.stem}
    assert configs == set(STATIC)
    for name in configs:
        models = re.findall(r"^\s*model\s*=\s*(\S+)", _config(name), re.MULTILINE)
        assert models == [f"Nova/Parts/Assets/{name}"], "no other model, stock's least of all: a mod may take it away"


@pytest.mark.parametrize("name", sorted(STATIC))
def test_model_and_config_agree(name: str, tmp_path: Path) -> None:
    spec = STATIC[name]()
    built = build_part(spec, tmp_path)
    assert built.cfg_path is None and not list(tmp_path.glob("*.cfg")), "the config is the hand-written one"
    assert read_mu(built.mu_path).name == name

    wanted = _nodes("\n".join(node.to_cfg_line() for node in spec.attach_nodes))
    config = _nodes(_config(name))
    assert config.keys() == wanted.keys()
    for key, node in wanted.items():
        assert config[key] == pytest.approx(node, abs=1e-6), key
        # The part's surface is at its node: nothing of the model is beyond it.
        position, out = np.array(node[:3]), np.array(node[3:])
        centre, size = np.array(built.bounds_center), np.array(built.bounds_size)
        assert np.dot(centre - position, out) + np.dot(size / 2.0, np.abs(out)) == pytest.approx(0.0, abs=1e-4), key


def test_procedural_models_are_the_default_shapes(tmp_path: Path) -> None:
    payload = default_shape("NovaPayload")
    d, length = payload["diameter_m"], payload["length_m"]
    assert build_part(STATIC["NovaPayload"](), tmp_path).bounds_size == pytest.approx((d, length, d), abs=0.005 * d)
    d = default_shape("NovaPayloadAdapter")["diameter_m"]
    size = build_part(STATIC["NovaPayloadAdapter"](), tmp_path).bounds_size
    assert (size[0], size[2]) == pytest.approx((d, d), abs=0.005 * d)
