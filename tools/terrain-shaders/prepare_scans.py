# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.1.3", "scipy==1.14.1", "pillow==11.0.0"]
# ///
"""The ground's textures from scanned surfaces, as make_textures.py makes them
from noise: the same files, for the same array.

    prepare_scans.py prepare <out>    the array's pictures [--only rock,sand] [--extra]
    prepare_scans.py fetch            downloads what scans.toml lists and is not there
    prepare_scans.py credits          writes the scans' NOTICE.md

The scans are in a repository of their own, the submodule external/nova-assets,
as they were downloaded, and are checked against scans.toml's SHA-256 before
they are read. Only `fetch`, for adding one, uses the network. build.sh runs this (`build.sh scans`) with Python's -I, because it
reads other people's files. An archive is never unpacked, only the pictures
named in scans.toml are read.

What a scan needs before it can be the ground:
  - Its colour is taken out, as the planet's palette gives that. Each channel
    is divided by its mean, so lighter and darker stay, and `hue` of the
    difference between the channels.
  - Light and dark, lean and height wider than `even` of a tile are taken out,
    and places of strong contrast are evened with weak ones: a tile must have
    no landmark. (The scans tile by themselves already.)
  - `contrast` is the deviation of its lightness, `slope` the mean lean of its
    normals in degrees. They are chosen by eye, so that no layer shouts.
  - Normals are x right, y up (OpenGL's); the script checks that they lean as
    the scan's own height does, so that a file of the other kind is refused.
A layer may lie on one that make_textures.py generates (`over`): scans have no
craters. A layer of make_textures.py that scans.toml does not name is generated.
"""
import argparse
import hashlib
import importlib.util
import io
import os
import sys
import time
import tomllib
import urllib.request
import zipfile

import numpy as np
from PIL import Image

here = os.path.dirname(os.path.abspath(__file__))
root = os.path.normpath(os.path.join(here, "../../external/nova-assets/terrain"))
spec = importlib.util.spec_from_file_location("make_textures", os.path.join(here, "make_textures.py"))
made = importlib.util.module_from_spec(spec)
spec.loader.exec_module(made)
N = made.N


def blur(f, s):
    """made.blur, in frequencies: as quick for a wide blur as for a narrow."""
    w = np.fft.fftfreq(N)
    v = np.fft.rfftfreq(N)
    s = s * N / 1024
    keep = np.exp(-2 * (np.pi * s) ** 2 * (w[:, None] ** 2 + v[None, :] ** 2))
    return np.fft.irfft2(np.fft.rfft2(f) * keep, s=(N, N))


def listed():
    with open(os.path.join(here, "scans.toml"), "rb") as f:
        return tomllib.load(f)


def path_of(scan, file):
    return os.path.join(root, scan["name"], os.path.basename(file["url"].split("file=")[-1]))


def sha256(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def fetch():
    unlisted = False
    for scan in listed()["scan"]:
        for file in scan["file"]:
            path = path_of(scan, file)
            if os.path.exists(path):
                continue
            os.makedirs(os.path.dirname(path), exist_ok=True)
            ask = urllib.request.Request(file["url"], headers={"User-Agent": "texture-fetch/1.0"})
            with urllib.request.urlopen(ask, timeout=120) as r, open(path + ".part", "wb") as f:
                while part := r.read(1 << 20):
                    f.write(part)
            have = sha256(path + ".part")
            if have != file.get("sha256", have):
                sys.exit(f"{file['url']} is no longer the file scans.toml lists: its SHA-256 is {have}, kept as {path}.part")
            os.rename(path + ".part", path)
            print(f"{scan['name']}: {os.path.basename(path)}, {os.path.getsize(path) / 1e6:.0f} MB", flush=True)
            if "sha256" not in file:
                unlisted = True
                print(f'  sha256 = "{have}"')
            time.sleep(1)
    if unlisted:
        sys.exit("scans.toml lacks the SHA-256 printed above")
    check()


def check():
    """Every file scans.toml lists is there, and is the one it lists."""
    wrong = []
    for scan in listed()["scan"]:
        for file in scan["file"]:
            path = path_of(scan, file)
            if not os.path.exists(path):
                wrong.append(f"{path} is missing")
            elif (have := sha256(path)) != file.get("sha256"):
                wrong.append(f"{path} is not the file scans.toml lists: its SHA-256 is {have}")
    if wrong:
        sys.exit("\n".join(wrong))


def pictures(scan):
    """Its colour (as stored, 0 to 1), its normals and its height, each with
    rows running up, at the array's size."""
    found = {}
    for file in scan["file"]:
        path = path_of(scan, file)
        for kind in ("colour", "normal", "height"):
            if kind not in file:
                continue
            if zipfile.is_zipfile(path):
                with zipfile.ZipFile(path) as z:
                    data = io.BytesIO(z.read(file[kind]))
            else:
                data = path
            found[kind] = small(Image.open(data))
    return found["colour"][..., :3], found["normal"][..., :3] * 2 - 1, found["height"][..., 0]


def small(picture):
    deep = picture.mode.startswith("I")
    a = np.asarray(picture if deep or picture.mode == "L" else picture.convert("RGB"), dtype=np.float64)
    a = a / (65535 if deep else 255)
    if a.ndim == 2:
        a = a[..., None]
    k = a.shape[0] // N
    if a.shape[0] != a.shape[1] or a.shape[0] != k * N:
        sys.exit(f"a picture of {a.shape[1]} by {a.shape[0]} is not a tile of {N}")
    return a.reshape(N, k, N, k, -1).mean((1, 3))[::-1]


def even(f, across):
    """Without what is wider than `across` tiles, and its strong places evened
    with its weak ones, partly. Mean 0, deviation 1, no far outliers."""
    s = across * 1024 / 2
    f = f - blur(f, s)
    local = np.sqrt(np.maximum(blur(f * f, s), 1e-9))
    f = made.unit(f / (0.35 * local.mean() + 0.65 * local))
    return made.unit(3 * np.tanh(f / 3))


def scanned(scan, layer):
    """Height (deviation 1), lightness, the difference in hue of red and blue
    from green, and the slopes of the ground, up to the right and up."""
    colour, normal, height = pictures(scan)
    across = layer.get("even", 0.35)
    log = np.log(np.maximum(colour, 0.02))
    light = layer["contrast"] * even(log @ [0.3, 0.6, 0.1], across)
    # Of its own seed: no two layers have the same tufts.
    light = light + layer.get("patches", 0) * made.noise(300 + sum(layer["name"].encode()), 5, 24, 0.5)
    hue = []
    for c in (0, 2):
        h = log[..., c] - log[..., 1]
        hue.append(layer.get("hue", 0.6) * np.clip(h - blur(h, across * 512), -0.5, 0.5))
    z = np.maximum(normal[..., 2], 0.15)
    slope = [-normal[..., 0] / z, -normal[..., 1] / z]
    height = height - blur(height, across * 512)
    for axis, s in ((1, slope[0]), (0, slope[1])):
        rise = np.roll(height, -1, axis) - np.roll(height, 1, axis)
        agree = np.corrcoef(rise.ravel(), s.ravel())[0, 1]
        if agree < 0.1:
            sys.exit(f"{scan['name']}: its normals do not lean as its height does ({'xy'[1 - axis]}: {agree:.2f})")
    slope = [s - blur(s, across * 512) for s in slope]
    # As steep as asked, on the whole.
    lean = np.hypot(*slope)
    lo, hi = 0.0, 50.0
    for _ in range(40):
        k = (lo + hi) / 2
        if np.degrees(np.arctan(limited(k * lean))).mean() < layer["slope"]:
            lo = k
        else:
            hi = k
    return made.unit(height), light, hue, [k * s for s in slope]


def limited(slope):
    return slope / np.sqrt(1 + (slope / 1.6) ** 2)  # no steeper than 58 degrees


def bytes_of(height, light, hue, slope, cover=None):
    base = np.exp(light)
    rgb = np.stack([base * np.exp(hue[0]), base, base * np.exp(hue[1])], -1)
    rgb *= 0.5 / rgb.mean((0, 1))
    for _ in range(12):  # clipping moves the mean
        rgb = np.clip(rgb * (0.5 / rgb.mean((0, 1))), 0, 1)
    steep = np.hypot(*slope)
    soft = limited(steep) / np.maximum(steep, 1e-9)
    n = np.stack([-slope[0] * soft, -slope[1] * soft, np.ones((N, N))], -1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True)
    n[..., :2] -= n[..., :2].mean((0, 1))
    # The height as the shader blends layers by it: make_textures.py's rule.
    alpha = made.finish(height, 0 * light, 0 * light, cover)[0][..., 3] / 255
    byte = lambda f: (np.clip(f, 0, 1) * 255 + 0.5).astype(np.uint8)
    return byte(np.concatenate([rgb, alpha[..., None]], -1)), byte(n * 0.5 + 0.5)


def generated(name):
    """A layer of make_textures.py, as bytes_of takes it."""
    height, light, hue, *cover = getattr(made, name)()
    light = 1.35 * (light - 0.7 * blur(light, N / 5))
    hue = hue - 0.7 * blur(hue, N / 5)
    metre = N / 4.0
    slope = [(np.roll(height, -1, a) - np.roll(height, 1, a)) * metre / 2 for a in (1, 0)]
    return height, light, [0.9 * hue, -1.0 * hue], slope, *cover


def layer_of(scans, layer):
    scan = scanned(scans[layer["scan"]], layer)
    if "over" not in layer:
        return bytes_of(*scan)
    under = generated(layer["over"])
    keep, lift = layer["under"], layer["lift"]
    return bytes_of(made.unit(under[0]) + lift * scan[0], keep * under[1] + scan[1],
                    [keep * a + b for a, b in zip(under[2], scan[2])], [keep * a + b for a, b in zip(under[3], scan[3])], *under[4:])


def prepare(out, only, extra):
    check()
    os.makedirs(out, exist_ok=True)
    every = listed()
    scans = {s["name"]: s for s in every["scan"]}
    from_scan = {l["name"]: l for l in every["layer"]}
    names = [f.__name__ for f in made.LAYERS]
    more = [n for n in from_scan if n not in names]
    if wrong := [n for n in more if not from_scan[n].get("extra")]:
        sys.exit(f"scans.toml: no layer of the array is named {', '.join(wrong)}")
    for k, name in enumerate(names + (more if extra else [])):
        if only and name not in only:
            continue
        layer = from_scan.get(name)
        albedo, normal = layer_of(scans, layer) if layer else made.finish(*getattr(made, name)())
        made.save(f"{out}/{k:02}-{name}-albedo.png", albedo)
        made.save(f"{out}/{k:02}-{name}-normal.png", normal)
        lean = np.degrees(np.arccos(np.clip(normal[..., 2] / 127.5 - 1, -1, 1))).mean()
        print(f"{k:2} {name:9} {layer['scan'] if layer else 'generated':24} mean {albedo[..., :3].mean((0, 1)).round(1)} "
              f"deviation {albedo[..., 1].std() / 255:.3f} slope {lean:.1f} deg", flush=True)


NOTICE = """# Scanned surfaces: notice

Written by Nova's `tools/terrain-shaders/prepare_scans.py credits` from the
`scans.toml` beside it: change that, not this.

These files are other people's work, given to the public domain with
[CC0 1.0 Universal](https://creativecommons.org/publicdomain/zero/1.0/), whose
full text is [LICENSE](../LICENSE). They are not under Nova's own licence, and
Nova claims no authorship of them.

They are the originals, byte for byte as downloaded. What Nova builds from them
is altered: resized, its colour taken out, evened, and
partly laid over textures Nova generates. That is not what their authors made.

Neither site requires credit or an annotation. Both say the files may be
redistributed ([ambientCG](https://docs.ambientcg.com/license/),
[Poly Haven](https://polyhaven.com/license)). Neither ambientCG nor Poly Haven
has endorsed Nova. An archive also holds files Nova does not use, among them
the site's own preview picture, which ambientCG gives under CC0 too.
"""


def credits():
    every = listed()
    out = [NOTICE]
    for s in every["scan"]:
        used = ", ".join(l["name"] for l in every["layer"] if l.get("scan") == s["name"])
        credit = (f"Created using {s['title']} from ambientCG.com, licensed under the Creative Commons CC0 1.0 Universal License."
                  if s["site"] == "ambientCG" else f"{s['title']} by {s['author']}, from Poly Haven (polyhaven.com), CC0 1.0.")
        out.append(f"## {s['title']}\n\n{credit}\n\n- Page: <{s['page']}>\n- Site: {s['site']}\n- Author: {s['author']}\n"
                   f"- Licence: {s['licence']}\n- Resolution: {s['resolution']}\n- Fetched: {s['fetched']}\n"
                   f"- Changed: no, the original\n- Used for: {used}")
        for file in s["file"]:
            out[-1] += f"\n- File: `{s['name']}/{os.path.basename(path_of(s, file))}`\n  - from <{file['url']}>\n  - SHA-256 `{file['sha256']}`"
        out[-1] += "\n"
    with open(os.path.join(root, "NOTICE.md"), "w") as f:
        f.write("\n".join(out))


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("what", choices=["prepare", "fetch", "credits"])
    ap.add_argument("out", nargs="?")
    ap.add_argument("--only", default="")
    ap.add_argument("--extra", action="store_true")
    a = ap.parse_args()
    if a.what == "fetch":
        fetch()
    elif a.what == "credits":
        credits()
    elif a.out:
        prepare(a.out, [s for s in a.only.split(",") if s], a.extra)
    else:
        ap.error("prepare needs a directory to write to")
