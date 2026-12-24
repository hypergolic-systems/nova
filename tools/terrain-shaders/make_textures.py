# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.1.3", "scipy==1.14.1", "pillow==11.0.0"]
# ///
"""The ground's textures, from noise and seeds alone.

    uv run make_textures.py <output directory> [--size 1024] [--only rock,sand] [--stale]

--stale makes only what is missing or older than what makes it.

The layers and their order in the texture array, which Terrain.shader's
`_LayerOf` counts by, are the client's list, plugins/Nova.Client/Planet/Looks/
GroundLayer.cs: `RedDust` there is `red_dust` here, a function in this file or
in one of its own, layers/red_dust.py. Such a file is run as if it stood here:
it may use everything above LAYERS, and says how its ground is shown in
sheet pictures, `SHOWN["red_dust"] = (r, g, b)`, linear.

For each layer: <n>-<name>-albedo.png, whose alpha is
the height, and <n>-<name>-normal.png (x right, y up). Also sheet.png, each
layer tiled two by two under a low light, to look at.

Every texture tiles. The albedo's mean is mid-grey (0.5 as stored): the ground's
colour is the planet's palette, and a texture only varies it. One tile is drawn
at 0.8 m to 12.5 km across, so nothing in one says how big it is too loudly.
"""
import argparse
import os
import re

import numpy as np
from PIL import Image
from scipy.ndimage import gaussian_filter
from scipy.spatial import cKDTree

N = 1024


def rng(seed):
    return np.random.default_rng(seed)


def grid():
    a = (np.arange(N) + 0.5) / N
    return np.meshgrid(a, a)  # x, y in 0..1; y is up


def unit(f):
    """Mean 0, deviation 1."""
    return (f - f.mean()) / (f.std() + 1e-12)


def rank(f):
    """0 to 1, evenly spread."""
    order = np.empty(f.size)
    order[np.argsort(f, axis=None, kind="stable")] = np.linspace(0, 1, f.size)
    return order.reshape(f.shape)


def step(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def noise(seed, lo, hi=1e9, beta=1.0, stretch=(1, 1)):
    """Smooth noise with `lo` to `hi` waves across the tile, amplitude falling
    as frequency to the -beta. `stretch` draws it out along x or y."""
    white = np.fft.fft2(rng(seed).standard_normal((N, N)))
    f = np.fft.fftfreq(N) * N
    fx, fy = np.meshgrid(f * stretch[0], f * stretch[1])
    r = np.hypot(fx, fy)
    r[0, 0] = 1
    keep = r ** -(beta + 1.0) * step(lo * 0.5, lo, r) * (1 - step(hi, hi * 1.6, r))
    keep[0, 0] = 0
    return unit(np.fft.ifft2(white * keep).real)


def cells(seed, count, k=2, warp=0.0, squash=1.0):
    """Distances (in tiles) to the k nearest of `count` points, and which."""
    pts = rng(seed).random((count, 2))
    x, y = grid()
    if warp:
        x = x + warp * noise(seed + 1, 4, 60)
        y = y + warp * noise(seed + 2, 4, 60)
    at = np.stack([(x % 1).ravel(), (y % 1).ravel()], 1) % 1.0
    d, i = cKDTree(pts, boxsize=1.0).query(at, k=k)
    return d.reshape(N, N, k), i.reshape(N, N, k), pts


def blur(f, s):
    return gaussian_filter(f, s * N / 1024, mode="wrap")


def stamp(target, tint, x, y, radius, draw):
    """Call draw(dx, dy) -> (height, mask) on the pixels within `radius` tiles of
    (x, y); the higher wins. `tint` takes the value given with the mask."""
    r = int(np.ceil(radius * N)) + 1
    ci, cj = int(x * N), int(y * N)
    ii = np.arange(ci - r, ci + r + 1)
    jj = np.arange(cj - r, cj + r + 1)
    dx, dy = np.meshgrid((ii + 0.5) / N - x, (jj + 0.5) / N - y)
    h, mask, value = draw(dx, dy)
    ix = np.ix_(jj % N, ii % N)
    old = target[ix]
    win = mask & (h > old)
    old[win] = h[win]
    target[ix] = old
    t = tint[ix]
    t[win] = value if np.isscalar(value) else value[win]
    tint[ix] = t


def blades(seed, count, length, width, lean=0.0):
    """Thin curved strokes lying over each other: height 0..1 and a value for
    each blade."""
    r = rng(seed)
    h, v = np.zeros((N, N)), np.full((N, N), -1.0)
    steps = int(length * N * 1.6)
    t = np.linspace(0, 1, steps)
    x0, y0 = r.random(count), r.random(count)
    a0 = r.random(count) * 2 * np.pi
    if lean:
        a0 = lean + r.normal(0, 0.7, count)
    bend = r.normal(0, 1.1, count)
    size = r.uniform(0.45, 1.0, count) * length
    base = r.uniform(0.0, 0.55, count)
    value = r.random(count)
    for w in range(-2, 3):
        # Across the blade; it narrows to its tip and is ridged.
        a = a0[:, None] + bend[:, None] * t[None, :]
        px = x0[:, None] + size[:, None] * np.cumsum(np.cos(a), 1) / steps
        py = y0[:, None] + size[:, None] * np.cumsum(np.sin(a), 1) / steps
        off = w / 2 * width * (1 - t[None, :]) ** 0.6
        px = px - np.sin(a) * off
        py = py + np.cos(a) * off
        hh = base[:, None] + 0.45 * np.sin(np.pi * (0.15 + 0.75 * t[None, :])) * (1 - 0.15 * abs(w))
        i = (np.floor(px * N).astype(int) % N).ravel()
        j = (np.floor(py * N).astype(int) % N).ravel()
        flat = hh.ravel()
        val = np.repeat(value, steps)
        order = np.argsort(flat, kind="stable")
        i, j, flat, val = i[order], j[order], flat[order], val[order]
        win = flat > h[j, i]
        # Sorted, so the last written at a pixel is the highest.
        h[j[win], i[win]] = flat[win]
        v[j[win], i[win]] = val[win]
    return h, v


def stones(seed, count, small, large, power=2.5, flat=0.55):
    """Rounded, faceted stones, sizes by a power law. Height 0..1 of the
    largest, and a value for each stone (-1 where there is none)."""
    r = rng(seed)
    h, v = np.zeros((N, N)), np.full((N, N), -1.0)
    u = r.random(count)
    radii = np.minimum(small * (1 - u) ** (-1 / power), large)
    for k in range(count):
        rad, a, s = radii[k], r.random() * np.pi, r.uniform(0.6, 1.0)
        faces = r.random(7) * 2 * np.pi
        cut = r.uniform(0.62, 1.0, 7)
        val = r.random()

        def draw(dx, dy):
            x = (dx * np.cos(a) + dy * np.sin(a)) / rad
            y = (-dx * np.sin(a) + dy * np.cos(a)) / (rad * s)
            q = np.hypot(x, y)
            for f, c in zip(faces, cut):
                q = np.maximum(q, (x * np.cos(f) + y * np.sin(f)) / c)
            top = np.sqrt(np.clip(1 - q**2.4, 0, 1)) * flat * rad / large
            return top, q < 1, val

        stamp(h, v, r.random(), r.random(), rad, draw)
    return h, v


def craters(seed, count, small, large, power=2.0):
    """Bowls with raised rims, worn to different degrees, and how fresh the
    ground is."""
    r = rng(seed)
    h, fresh = np.zeros((N, N)), np.zeros((N, N))
    u = r.random(count)
    radii = np.sort(np.minimum(small * (1 - u) ** (-1 / power), large))[::-1]
    for rad in radii:
        x, y, age = r.random(), r.random(), r.random() ** 0.6
        reach = 2.2 * rad
        n = int(np.ceil(reach * N)) + 1
        ci, cj = int(x * N), int(y * N)
        ii, jj = np.arange(ci - n, ci + n + 1), np.arange(cj - n, cj + n + 1)
        dx, dy = np.meshgrid((ii + 0.5) / N - x, (jj + 0.5) / N - y)
        ang = np.arctan2(dy, dx)
        wob = 1 + 0.05 * np.sin(3 * ang + r.random() * 6) + 0.04 * np.sin(5 * ang + r.random() * 6)
        q = np.hypot(dx, dy) / (rad * wob)
        soft = 1 - 0.75 * age
        bowl = np.where(q < 1, 1.25 * q**2 - 1.0, 0.25 * np.exp(-((q - 1) / 0.32)))
        bowl *= step(2.1, 1.5, q)
        ix = np.ix_(jj % N, ii % N)
        np.add.at(h, ix, bowl * rad * soft)
        np.maximum.at(fresh, ix, (1 - age) * step(2.0, 0.9, q))
    return h, fresh


def ridged(seed, octaves, lo, gain=0.5):
    total, amp = 0, 1.0
    weight = 1.0
    for o in range(octaves):
        r = 1 - np.minimum(np.abs(noise(seed + o, lo * 2**o, lo * 2**o * 1.6, 0.0)) / 1.6, 1)
        r = r**2 * weight
        total = total + r * amp
        weight = np.clip(r * 1.6, 0, 1)
        amp *= gain
    return unit(total)


# ---- The layers: each gives height in metres on a 4 m tile, how light the
# ground is (about 0), and a hue (reds up, blues down, about 0).


def grass():
    h, v = blades(10, 26000, 0.055, 0.0032)
    under = noise(11, 6, 60, 0.6)
    tuft = noise(12, 4, 16, 0.4)
    light = 0.75 * (h - h.mean()) + 0.12 * (v - 0.5) + 0.08 * tuft
    hue = 0.10 * (v - 0.5) + 0.05 * tuft + 0.03 * (v > 0.93)
    return 0.05 * h + 0.012 * under + 0.012 * tuft, light, hue


def forest():
    # Leaves in several sizes, twigs, and moss between.
    r = rng(20)
    h, v = np.zeros((N, N)), np.full((N, N), -1.0)
    for k in range(5200):
        a, size, val, lift = r.random() * 2 * np.pi, r.uniform(0.008, 0.021), r.random(), r.uniform(0.1, 0.8)
        tilt = r.normal(0, 0.25, 2)
        narrow = r.uniform(0.32, 0.6)

        def draw(dx, dy):
            x = (dx * np.cos(a) + dy * np.sin(a)) / size
            y = (-dx * np.sin(a) + dy * np.cos(a)) / (size * narrow)
            edge = np.abs(y) - np.clip(1 - x**2, 0, 1)
            top = lift + tilt[0] * x + tilt[1] * y - 0.12 * np.exp(-((y / 0.12) ** 2))
            return top, (edge < 0) & (np.abs(x) < 1), val

        stamp(h, v, r.random(), r.random(), size, draw)
    twig, tv = blades(21, 500, 0.12, 0.004)
    on = twig > 0.25
    h = np.where(on, np.maximum(h, 0.9 + 0.2 * twig), h)
    moss = noise(22, 5, 90, 0.7)
    light = 0.55 * (h - h.mean()) + 0.24 * np.where(v >= 0, v - 0.5, -0.2) + 0.06 * moss
    light = np.where(on, light + 0.1, light)
    hue = np.where(v >= 0, 0.26 * (v - 0.45), -0.04) + 0.03 * moss
    hue = np.where(on, 0.06, hue)
    return 0.035 * h + 0.02 * moss, light, hue


def steppe():
    d, _, _ = cells(30, 260, 2, 0.012)
    crack = step(0.0, 0.010, d[..., 1] - d[..., 0])
    patch = noise(31, 4, 14, 0.5)
    straw, v = blades(32, 9000, 0.05, 0.0026)
    keep = step(-0.3, 0.5, patch + 0.5 * noise(33, 20, 80, 0.3))
    straw = straw * keep
    on = straw > 0.08
    soil = noise(34, 8, 300, 0.6)
    peb, pv = stones(35, 1500, 0.0022, 0.012)
    light = 0.10 * soil - 0.16 * (1 - crack) + np.where(on, 0.04 + 0.45 * (straw - 0.3) + 0.14 * (v - 0.5), 0) + np.where(peb > 0, 0.12 * pv, 0)
    hue = np.where(on, 0.03, 0.0) + 0.012 * patch
    return 0.045 * straw + 0.014 * crack + 0.008 * soil + 0.03 * peb, light, hue


def ripples(seed, waves, bend, sharp):
    """Crests across the tile, `waves` a whole number each way so they meet."""
    x, y = grid()
    # The bend stays gentler than the waves, or the crests close into rings.
    phase = waves[0] * x + waves[1] * y + bend * noise(seed, 1, 4, 1.5) + 0.06 * noise(seed + 1, 8, 24, 0.7)
    t = phase % 1.0
    return np.where(t < sharp, step(0, sharp, t), step(1, sharp, t))


def sand():
    a = ripples(40, (5, 19), 0.8, 0.68)
    fade = 0.25 + 0.75 * step(-1.6, 0.8, noise(42, 3, 9, 0.5))
    swell = noise(43, 3, 10, 0.8)
    grain = noise(44, 120, 1000, -0.3)
    a = blur(a, 1.2)
    light = 0.13 * (a - 0.5) * fade + 0.03 * swell + 0.055 * grain
    return 0.030 * a * fade + 0.012 * swell + 0.0009 * grain, light, 0.015 * swell


def rock():
    # Ribs and gullies with broken faces between them. No closed outlines:
    # drawn kilometres wide on a mountain, they are a jigsaw.
    x, y = grid()
    out, face = 0, 0
    for k, (count, amp) in enumerate([(40, 0.5), (260, 0.42), (1500, 0.2)]):
        d, i, pts = cells(50 + 5 * k, count, 2, 0.045 / (k + 1))
        r = rng(90 + k)
        tilt, lift = r.normal(0, 1.0, (count, 2)), r.normal(0, 1, count)
        dx = (x - pts[i[..., 0], 0] + 0.5) % 1 - 0.5
        dy = (y - pts[i[..., 0], 1] + 0.5) % 1 - 0.5
        s = np.sqrt(count)
        out = out + amp * ((dx * tilt[i[..., 0], 0] + dy * tilt[i[..., 0], 1]) * s + 0.4 * lift[i[..., 0]])
        face = face + amp * lift[i[..., 0]]
    out = blur(out, 1.2)
    # Ridged noise draws nets; this is rough at every size, leaning over.
    rib = noise(70, 4, 500, 1.1)
    rib = unit(rib - 0.35 * np.abs(noise(71, 6, 300, 1.0)))
    crack = np.zeros((N, N))
    for k, waves in enumerate([7, 17, 41]):
        n = noise(170 + k, waves, waves * 8, 0.9)
        # Broken off here and there, so that none closes.
        crack -= (1 - np.clip(np.abs(n) / 0.10, 0, 1)) * step(-0.1, 0.8, noise(180 + k, waves / 2, waves * 2, 0.6)) / (k + 1)
    crack = blur(crack, 0.8)
    fine = noise(77, 60, 600, 0.4)
    h = 0.060 * out + 0.055 * rib + 0.030 * crack + 0.004 * fine
    dip = h - blur(h, 18)
    light = 0.03 * unit(face) + 0.11 * np.clip(unit(dip), -2.8, 1.2) + 0.06 * noise(78, 4, 200, 0.8) + 0.05 * crack + 0.04 * fine
    return h, light, 0.02 * noise(79, 3, 20, 0.7)


def snow():
    # Soft drifts, low lips where the wind has cut the crust, fine grain.
    drift = noise(80, 2, 9, 1.6)
    crust = blur(ripples(81, (3, 8), 0.7, 0.8), 5)
    where = step(0.0, 1.4, noise(83, 2, 8, 0.8))
    ruffle = noise(84, 10, 90, 1.4, (0.5, 1.3))
    grain = noise(85, 200, 1000, -0.4)
    h = 0.030 * drift + 0.028 * crust * where + 0.0045 * ruffle + 0.0004 * grain
    light = 0.012 * drift + 0.03 * (crust - 0.5) * where + 0.010 * ruffle + 0.018 * grain
    return h, light, -0.006 * drift


def beach():
    swell = noise(100, 3, 14, 1.0)
    a = blur(ripples(101, (3, 11), 0.5, 0.6), 4)
    grain = noise(103, 120, 1000, -0.3)
    peb, pv = stones(104, 1100, 0.0022, 0.016, 2.6)
    shell, sv = stones(105, 90, 0.004, 0.009, 4.0, 0.4)
    light = 0.03 * swell + 0.04 * (a - 0.5) + 0.05 * grain + np.where(peb > 0, 0.34 * (pv - 0.62), 0)
    light = np.where(shell > 0, 0.26, light)
    hue = 0.012 * swell + np.where(peb > 0, 0.10 * (pv - 0.5), 0)
    return 0.012 * a + 0.022 * swell + 0.05 * peb + 0.02 * shell + 0.001 * grain, light, hue


def volcanic():
    # Clinker: rough lumps full of bubbles, ropes in the smoother flow.
    d, i, _ = cells(110, 420, 2, 0.02)
    s = np.sqrt(420)
    lump = np.sqrt(np.clip(1 - (d[..., 0] * s / 0.95) ** 2, 0, 1)) * (0.5 + rng(111).random(420)[i[..., 0]])
    rope = ripples(112, (17, 7), 0.8, 0.5)
    where = step(-0.2, 0.5, noise(114, 3, 9, 0.8))
    pit = np.zeros((N, N))
    for k, count in enumerate([3500, 1100]):
        dd, _, _ = cells(115 + 3 * k, count, 1 + 1)
        pit -= np.clip(1 - dd[..., 0] * np.sqrt(count) / 0.34, 0, 1) ** 0.6 * (0.4 + 0.5 * k)
    rough = ridged(125, 5, 8, 0.6)
    h = 0.075 * lump * where + 0.030 * rope * (1 - where) + 0.018 * pit + 0.012 * rough
    light = 0.20 * unit(h - blur(h, 10)).clip(-2.5, 2) * 0.7 + 0.10 * pit + 0.05 * noise(130, 4, 40, 0.8)
    return h, light, 0.10 * step(0.9, 1.9, noise(131, 3, 20, 0.9)) + 0.02 * rough


def regolith():
    c, fresh = craters(140, 1100, 0.0050, 0.045, 1.7)
    c = blur(c, 1.0)
    dust = noise(141, 5, 400, 1.0)
    clod = noise(142, 60, 500, 0.2)
    peb, pv = stones(143, 700, 0.0018, 0.011, 2.4)
    light = 0.055 * dust + 0.05 * clod + 0.17 * fresh + np.where(peb > 0, 0.05 + 0.18 * pv, 0)
    return 1.6 * c + 0.010 * dust + 0.0013 * clod + 0.035 * peb, light, 0.008 * dust


def mare():
    c, fresh = craters(150, 420, 0.004, 0.06, 1.9)
    c = blur(c, 1.4)
    dust = noise(151, 4, 300, 1.2)
    clod = noise(152, 80, 600, 0.1)
    peb, pv = stones(153, 1700, 0.0018, 0.020, 2.1)
    light = 0.05 * dust + 0.05 * clod + 0.12 * fresh + np.where(peb > 0, 0.02 + 0.26 * pv, 0)
    return 1.5 * c + 0.010 * dust + 0.0014 * clod + 0.055 * peb, light, 0.010 * noise(154, 3, 12, 0.8)


def red_dust():
    a = blur(ripples(160, (13, 5), 0.6, 0.62), 2)
    fade = step(-0.4, 1.0, noise(162, 3, 9, 0.6))
    dust = noise(163, 4, 300, 1.1)
    grain = noise(164, 120, 1000, -0.2)
    peb, pv = stones(165, 1300, 0.0020, 0.018, 2.2)
    on = peb > 0
    light = 0.05 * dust + 0.08 * (a - 0.5) * fade + 0.04 * grain + np.where(on, -0.24 + 0.22 * pv, 0)
    return 0.020 * a * fade + 0.018 * dust + 0.0008 * grain + 0.05 * peb, light, 0.012 * dust - 0.10 * on


# ---- What grows, seen from tens of metres to tens of kilometres
# (Terrain.shader's `seen_as`): not blades and leaves but clumps, bushes and
# crowns. One picture serves tiles of 20 m to 12.5 km, so each is as uneven at
# one size as at the next. They give a fourth thing: what stands out where this
# ground meets another, in clumps rather than bush by bush.


def bushes(seed, count, small, large, where=None, power=2.2):
    """Round lumpy crowns: height 0..1 and a value for each (-1: none)."""
    r = rng(seed)
    h, v = np.zeros((N, N)), np.full((N, N), -1.0)
    radii = np.minimum(small * (1 - r.random(count)) ** (-1 / power), large)
    for rad in np.sort(radii):
        x, y, val, turn = r.random(), r.random(), r.random(), r.random(3) * 6.3
        # Fewer and smaller where little grows.
        if where is not None:
            much = where[int(y * N) % N, int(x * N) % N]
            if r.random() > much:
                continue
            rad = rad * (0.6 + 0.4 * much)

        def draw(dx, dy):
            a = np.arctan2(dy, dx)
            q = np.hypot(dx, dy) / (rad * (1 + 0.13 * np.sin(3 * a + turn[0]) + 0.10 * np.sin(5 * a + turn[1]) + 0.07 * np.sin(8 * a + turn[2])))
            return (0.45 + 0.55 * val) * np.sqrt(np.clip(1 - q**2, 0, 1)) * (0.4 + 0.6 * rad / large) + 0.02, q < 1, val

        stamp(h, v, x, y, rad, draw)
    return h, v


def meadow():
    wet = noise(200, 4, 60, 0.6)
    worn = step(0.5, 1.1, noise(202, 7, 160, 0.6))
    tuft, tv = bushes(203, 9000, 0.0022, 0.007, 0.35 + 0.65 * step(-1.2, 0.8, noise(204, 4, 40, 0.5)))
    # No wider than a tree in the tiles of 500 m: wider, they are dark discs.
    bush, bv = bushes(206, 2600, 0.0018, 0.0055, step(0.3, 1.5, wet))
    # Lush and thin grass by turns, many times in a tile.
    lush = noise(211, 22, 260, 0.35)
    grain = noise(208, 60, 500, 0.4)
    on, big = tuft > 0, bush > 0
    # What is wide in it is quiet: seen from above, a field's blotches are the
    # first thing to look painted.
    light = -0.03 * wet + 0.03 * worn + 0.045 * grain - 0.07 * lush + np.where(on, 0.16 * (tv - 0.55) + 0.10 * tuft, -0.03)
    light = np.where(big, -0.30 + 0.30 * bush + 0.14 * bv, light)
    hue = 0.014 * noise(209, 6, 60, 0.6) + 0.022 * worn - 0.008 * wet - 0.030 * lush
    hue = np.where(big, -0.02, hue)
    height = 0.030 * tuft + 0.095 * bush + 0.020 * noise(210, 3, 60, 1.0) + 0.0015 * grain
    return height, light, hue, 0.8 * unit(wet) + 0.45 * unit(height)


def canopy():
    thick = noise(220, 4, 50, 0.6)
    crown, cv = bushes(221, 11000, 0.0060, 0.017, 0.25 + 0.75 * step(-1.6, -0.5, thick), 2.6)
    # Leaves break up each crown.
    leaf = noise(223, 90, 500, 0.3)
    on = crown > 0
    light = np.where(on, -0.30 + 0.62 * crown + 0.30 * (cv - 0.5) + 0.05 * leaf, 0.10 + 0.05 * leaf) + 0.04 * thick
    hue = np.where(on, 0.16 * (cv - 0.5), 0.10) + 0.03 * noise(224, 3, 20, 0.8)
    height = 0.085 * crown + 0.003 * leaf * on
    return height, light, hue, 0.75 * unit(thick) + 0.6 * unit(height)


def scrub():
    dry = noise(240, 2, 40, 0.75)
    bush, bv = bushes(241, 4200, 0.0030, 0.011, 0.15 + 0.85 * step(-0.6, 1.4, dry))
    stone, sv = stones(243, 900, 0.0015, 0.007)
    grain = noise(244, 40, 500, 0.6)
    rill = np.clip(1 - np.abs(noise(245, 4, 40, 0.9)) / 0.10, 0, 1) * step(-0.2, 0.8, noise(246, 3, 12, 0.6))
    rill = blur(rill, 1.0)
    on = bush > 0
    light = 0.06 * grain - 0.07 * dry - 0.13 * rill + np.where(stone > 0, 0.10 * sv, 0)
    light = np.where(on, -0.42 + 0.40 * bush + 0.18 * bv, light)
    hue = np.where(on, -0.10, 0.03) + 0.03 * noise(247, 3, 20, 0.8)
    height = 0.060 * bush - 0.022 * rill + 0.010 * noise(248, 3, 80, 1.0) + 0.02 * stone + 0.002 * grain
    return height, light, hue, 0.7 * unit(dry) + 0.5 * unit(height)


SHOWN = {
    "grass": (.13, .22, .06), "forest": (.05, .12, .04), "steppe": (.36, .31, .14), "sand": (.55, .38, .20), "rock": (.22, .20, .18),
    "snow": (.85, .88, .92), "beach": (.50, .44, .30), "volcanic": (.08, .07, .07), "regolith": (.34, .33, .32), "mare": (.12, .12, .125),
    "red_dust": (.42, .17, .075), "meadow": (.13, .22, .06), "canopy": (.05, .12, .04), "scrub": (.36, .31, .14),
}


def listed():
    """The function that makes each layer of the client's list, in its order."""
    here = os.path.dirname(os.path.abspath(__file__))
    with open(os.path.join(here, "../../plugins/Nova.Client/Planet/Looks/GroundLayer.cs")) as f:
        body = re.sub(r"//.*", "", f.read()).split("enum GroundLayer", 1)[1]
    found = []
    for word in re.findall(r"\w+", body):
        name = re.sub(r"(?<!^)(?=[A-Z])", "_", word).lower()
        own = os.path.join(here, "layers", name + ".py")
        if name not in globals() and os.path.exists(own):
            with open(own) as f:
                exec(compile(f.read(), own, "exec"), globals())
        if not callable(globals().get(name)):
            raise SystemExit(f"GroundLayer.cs lists {word}, but nothing here makes `{name}`: write layers/{name}.py")
        found.append(globals()[name])
    return found


LAYERS = listed()


def finish(height, light, hue, cover=None):
    """Albedo with height in alpha, and the normal map, as bytes."""
    # Take out what would show the tile when it repeats side by side.
    light = light - 0.7 * blur(light, N / 5)
    hue = hue - 0.7 * blur(hue, N / 5)
    base = 0.5 * np.exp(1.35 * light)
    rgb = np.stack([base * np.exp(0.9 * hue), base, base * np.exp(-1.0 * hue)], -1)
    for _ in range(8):  # clipping moves the mean
        rgb = np.clip(rgb * (0.5 / rgb.mean((0, 1))), 0, 1)
    metre = N / 4.0
    dx = (np.roll(height, -1, 1) - np.roll(height, 1, 1)) * metre / 2
    dy = (np.roll(height, -1, 0) - np.roll(height, 1, 0)) * metre / 2
    slope = np.hypot(dx, dy)
    soft = 1 / np.sqrt(1 + (slope / 1.6) ** 2)  # no steeper than 58 degrees
    n = np.stack([-dx * soft, -dy * soft, np.ones_like(dx)], -1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True)
    # The mean lean is the ground's own, not the texture's.
    n[..., :2] -= n[..., :2].mean((0, 1))
    # Where grounds meet, the higher shows: each value as common as the next,
    # so that a ground's share of the area is its share (`shares`).
    alpha = rank(height if cover is None else cover)
    albedo = np.concatenate([rgb, alpha[..., None]], -1)
    byte = lambda f: (np.clip(f, 0, 1) * 255 + 0.5).astype(np.uint8)
    return byte(albedo), byte(n * 0.5 + 0.5)


def save(path, pixels):
    Image.fromarray(pixels[::-1].copy()).save(path)  # rows run down in a file


def main():
    global N
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--size", type=int, default=1024)
    ap.add_argument("--only", default="")
    ap.add_argument("--stale", action="store_true")
    a = ap.parse_args()
    N = a.size
    os.makedirs(a.out, exist_ok=True)
    # A picture under another's number, from when the list was another.
    names = [f"{k:02}-{l.__name__}" for k, l in enumerate(LAYERS)]
    for f in os.listdir(a.out):
        if (m := re.fullmatch(r"(?:look-)?(\d\d-\w+?)(?:-albedo|-normal)?\.png", f)) and m[1] not in names:
            os.remove(os.path.join(a.out, f))
    only = [s for s in a.only.split(",") if s]
    sun = np.array([-0.75, 0.35, 0.55])
    sun /= np.linalg.norm(sun)
    tiles = []
    for k, layer in enumerate(LAYERS):
        name = layer.__name__
        if only and name not in only:
            continue
        out = [f"{a.out}/{k:02}-{name}-albedo.png", f"{a.out}/{k:02}-{name}-normal.png"]
        by = max(os.path.getmtime(f) for f in (__file__, layer.__code__.co_filename))
        if a.stale and all(os.path.exists(f) and os.path.getmtime(f) > by for f in out):
            continue
        albedo, normal = finish(*layer())
        save(out[0], albedo)
        save(out[1], normal)
        n = normal / 255.0 * 2 - 1
        lit = np.clip(n @ sun, 0, 1)[..., None]
        c = np.power(np.array(SHOWN[name]), 1 / 2.2) * albedo[..., :3] / 255.0 * 2 * (0.15 + 1.1 * lit)
        half = (np.clip(c, 0, 1) * 255).astype(np.uint8)
        two = np.tile(half, (2, 2, 1))[::-1]
        Image.fromarray(two.copy()).resize((768, 768), Image.LANCZOS).save(f"{a.out}/look-{k:02}-{name}.png")
        tiles.append(f"{a.out}/look-{k:02}-{name}.png")
        print(f"{k:2} {name:9} albedo mean {albedo[..., :3].mean((0, 1)).round(1)} slope {np.degrees(np.arccos(np.clip(n[..., 2], -1, 1))).mean():.1f} deg", flush=True)


if __name__ == "__main__":
    main()
