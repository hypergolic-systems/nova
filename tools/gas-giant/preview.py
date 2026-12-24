#!/usr/bin/env -S uv run -q --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["moderngl", "numpy", "pillow"]
# ///
"""The gas giant's own shader (unity/Assets/Nova/GasGiant.cginc) read as GLSL
and drawn without Unity or a display, to work on its look: seconds a round.

  preview.py <textures dir> <out dir> [view ...]     NOVA_JOOL_SIZE=1280x800
                                                     NOVA_JOOL_DEVICE=1: another of EGL's devices

What KSP draws is Unity's to say: build.sh draw, and KSP itself."""
import math, os, re, sys, time
import moderngl, numpy as np
from PIL import Image

here = os.path.dirname(os.path.abspath(__file__))
R, DEG = 6.0e6, math.pi / 180

def look_of(path):
    """GasGiantLook's figures, from its C#."""
    text = open(path).read(); got = {}
    for name, args in re.findall(r"public (?:Color|Vector4) (\w+) = new (?:Color|Vector4)\(([^)]*)\)", text):
        got[name] = [eval(x.replace("f", "")) for x in args.split(",")]
    return got

def planet(path):
    jets, strips = [], []
    for line in open(path):
        f = line.split("#")[0].split()
        if f and f[0] == "jet": jets.append((float(f[1]) * DEG, float(f[2])))
        if f and f[0] == "storms": strips.append((float(f[1]) * DEG, float(f[2])))
    return jets, strips

def shader():
    src = open(os.path.join(here, "unity/Assets/Nova/GasGiant.cginc")).read()
    head = """#version 330
#define float2 vec2
#define float3 vec3
#define float4 vec4
#define lerp mix
#define frac fract
#define atan2 atan
#define samplerCUBE uniform samplerCube
#define sampler2D uniform sampler2D
#define texCUBElod(s, v) textureLod(s, (v).xyz, (v).w)
#define tex2Dlod(s, v) textureLod(s, (v).xy, (v).w)
#define tex2Dgrad textureGrad
"""
    return head + src + """
uniform vec3 eye; uniform mat3 view; uniform vec2 half_; uniform vec2 size; uniform float stars;
out vec4 to;
vec3 way(vec2 pixel) { vec2 s = (pixel / size * 2.0 - 1.0) * half_; return view * vec3(s, 1.0); }
void main() {
  vec3 l = way(gl_FragCoord.xy); float n = length(l);
  vec3 lx = view * vec3(2.0 * half_.x / size.x, 0, 0) / n, ly = view * vec3(0, 2.0 * half_.y / size.y, 0) / n;
  float r = length(eye), b = dot(eye, l / n);
  vec4 c = vec4(0);
  if (r < 1.06 || (b < 0.0 && b * b > (r - 1.06) * (r + 1.06))) c = GasGiant(eye, l / n, lx, ly);
  c = Shown(c, gl_FragCoord.xy);
  to = vec4(c.rgb + (1.0 - c.a) * stars, 1.0);
}
"""

def cube(ctx, file):
    a = np.fromfile(file, np.uint8); n = int(round(math.sqrt(a.size / 24)))
    t = ctx.texture_cube((n, n), 4, a.tobytes()); t.build_mipmaps(); t.filter = (moderngl.LINEAR_MIPMAP_LINEAR, moderngl.LINEAR); return t

def views():
    lines = [l.split() for l in open(os.path.join(here, "views.txt")) if l.strip() and l[0] != "#"]
    return {l[0]: tuple(float(x) for x in l[1:]) for l in lines}

def direction(lat, lon): return np.array([math.cos(lat * DEG) * math.cos(lon * DEG), math.sin(lat * DEG), math.cos(lat * DEG) * math.sin(lon * DEG)])

def main():
    tex, out, names = sys.argv[1], sys.argv[2], sys.argv[3:]
    os.makedirs(out, exist_ok=True)
    all_ = views(); names = names or list(all_)
    w, h = map(int, os.environ.get("NOVA_JOOL_SIZE", "1280x800").split("x"))
    ctx = moderngl.create_standalone_context(backend="egl", device_index=int(os.environ.get("NOVA_JOOL_DEVICE", "0")))
    prog = ctx.program(vertex_shader="#version 330\nin vec2 at; void main() { gl_Position = vec4(at, 0, 1); }", fragment_shader=shader())
    quad = ctx.vertex_array(prog, [(ctx.buffer(np.array([-1, -1, 3, -1, -1, 3], "f4").tobytes()), "2f", "at")])
    def put(n, v):
        if n in prog: prog[n].value = v
    ctx.enable_direct(0x884F)  # seamless cubes
    cube(ctx, tex + "/base.raw").use(0); cube(ctx, tex + "/storms.raw").use(1)
    a = np.fromfile(tex + "/detail.raw", np.uint8); n = int(math.sqrt(a.size / 4)); d = ctx.texture((n, n), 4, a.tobytes()); d.build_mipmaps(); d.filter = (moderngl.LINEAR_MIPMAP_LINEAR, moderngl.LINEAR); d.anisotropy = 8; d.use(2)
    put("_Base", 0); put("_Storms", 1); put("_Detail", 2)
    jets, strips = planet(os.path.join(here, "jool.txt"))
    for k, v in look_of(os.path.join(here, "../../plugins/Nova.Client/Planet/GasGiantLook.cs")).items(): put("_" + k, tuple(v))
    fbo = ctx.simple_framebuffer((w, h), 4); fbo.use()
    for name in names:
        la, lo, alt, hd, pi, field, sla, slo, ut = all_[name]
        turn = lambda lat, v: math.fmod(v * ut / (R * max(math.cos(lat), 0.2)), 2 * math.pi) % (2 * math.pi)
        put("_Jet", [(la_, turn(la_, v), max(1, round(2 * math.pi * 9.0 * math.cos(la_))), (i * 0.618) % 1) for i, (la_, v) in enumerate(jets)])
        put("_Turn", [(math.cos(turn(la_, v)), math.sin(turn(la_, v)), 0, 0) for la_, v in jets])
        put("_Strip", [(la_, math.cos(turn(0, v)), math.sin(turn(0, v)), 0) for la_, v in strips])
        # Laythe between the Sun and the place under the eye, a little aside.
        m = direction(-1, slo + 9) * 4.5
        put("_Moon", [(*m, 0.0833), (0, 0, 0, 0), (0, 0, 0, 0)]); put("_SunWide", 0.0038)
        up = direction(la, lo); east = direction(0, lo + 90); north = direction(la + 90, lo)
        level = north * math.cos(hd * DEG) + east * math.sin(hd * DEG)
        ahead = level * math.cos(pi * DEG) + up * math.sin(pi * DEG); above = up * math.cos(pi * DEG) - level * math.sin(pi * DEG)
        right = np.cross(ahead, above) * -1
        # East is to the right of north, seen from above.
        if np.dot(np.cross(above, ahead), right) < 0: right = -right
        if np.dot(right, east * math.cos(hd * DEG) - north * math.sin(hd * DEG)) < 0: right = -right
        t = math.tan(field * DEG / 2); s = direction(sla, slo)
        put("eye", tuple(up * (1 + alt / R))); put("view", tuple(np.concatenate([right, above, ahead]).tolist())); put("half_", (t * w / h, t)); put("size", (w, h)); put("_Sun", (*s, 1.0)); put("stars", 0.0)
        q = ctx.query(time=True); quad.render(); ctx.finish()
        with q: quad.render(); ctx.finish()
        Image.frombytes("RGB", (w, h), fbo.read(components=3)).transpose(Image.FLIP_TOP_BOTTOM).save(f"{out}/{name}.png")
        print(f"{name}: {q.elapsed / 1e6:.1f} ms on {ctx.info['GL_RENDERER']}")
main()
