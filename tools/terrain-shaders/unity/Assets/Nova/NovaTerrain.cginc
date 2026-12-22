// The two lit passes of Nova/Terrain. The interface is in Terrain.shader.
#ifndef NOVA_TERRAIN_INCLUDED
#define NOVA_TERRAIN_INCLUDED

#include "UnityCG.cginc"
#include "Lighting.cginc"
#include "AutoLight.cginc"

UNITY_DECLARE_TEX2DARRAY(_Albedo);
UNITY_DECLARE_TEX2DARRAY(_Normal);
float4 _Palette[8];
float _LayerOf[8];
float4 _TexOffset, _Up, _RockSlope, _RockShade, _HazeColour;
float _Beds, _DarkRock, _Morph, _PlanetRadius, _Detail, _NormalStrength, _Opacity, _HazeDensity, _HazeScaleHeight;

struct appdata {
  float4 vertex : POSITION;
  float3 normal : NORMAL;
  float4 w0 : TEXCOORD0;
  float4 w1 : TEXCOORD1;
  float3 morph : TEXCOORD2;
  float3 lean : TEXCOORD3;
};
struct v2f {
  float4 pos : SV_POSITION;
  float4 w0 : TEXCOORD0;
  float4 w1 : TEXCOORD1;
  float3 at : TEXCOORD2;
  float3 normal : TEXCOORD3;
  float3 world : TEXCOORD4;
  UNITY_LIGHTING_COORDS(5, 6)
};

v2f vert (appdata v) {
  v2f o;
  UNITY_INITIALIZE_OUTPUT(v2f, o);
  // Textured where it is drawn, so that a morphed edge agrees with its
  // neighbour.
  v.vertex.xyz += v.morph * _Morph;
  o.pos = UnityObjectToClipPos(v.vertex);
  o.w0 = v.w0;
  o.w1 = v.w1;
  o.at = v.vertex.xyz;
  o.normal = v.normal + v.lean * (2 * _Morph);
  o.world = mul(unity_ObjectToWorld, v.vertex).xyz;
  UNITY_TRANSFER_LIGHTING(o, float2(0, 0));
  return o;
}

// ---- Texture coordinates
//
// The largest tile is PERIOD metres. Each finer one is (3 + 4i) times it, as
// a complex number: 5 times smaller and turned 53 degrees. Its parts are whole
// numbers, so every scale repeats with PERIOD, and one wrapped offset serves
// them all.
#define PERIOD 12500.0
#define FINEST 6
static const float2 TURN[7] = {
  float2(1, 0), float2(3, 4), float2(-7, 24), float2(-117, 44),
  float2(-527, -336), float2(-237, -3116), float2(11753, -10296)
};
static const float PER[7] = { 1, 5, 25, 125, 625, 3125, 15625 };

float2 times(float2 a, float2 b) { return float2(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x); }

#ifdef NOVA_COUNT
static float samples = 0;
#endif

struct Texel { float4 colour; float2 slope; };

// A tile laid side by side would show, so each place takes the tile moved by
// one of several shifts, chosen by a smooth field in cells of half a tile:
// two shifts are blended where the field passes from one to the next.
uint hash (uint3 v) {
  v = v * 1664525u + 1013904223u;
  v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
  v ^= v >> 16u;
  v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
  return v.x ^ v.z;
}
float field (int level, float3 at, float3 offset) {
  float cells = 2 * PER[level];
  // Wide cells are found from the planet's centre, where a few centimetres do
  // not count, and never repeat. Fine ones need the wrapped offset.
  bool wide = level <= 2;
  if (wide) offset = _Up.xyz * _Up.w;
  float3 q = offset * (cells / PERIOD), whole = floor(q);
  float3 x = at * (cells / PERIOD) + (q - whole);
  float3 i = floor(x), f = x - i;
  f = f * f * (3 - 2 * f);
  i += whole;
  float v = 0;
  for (int k = 0; k < 8; k++) {
    float3 c = float3(k & 1, (k >> 1) & 1, k >> 2), n = i + c;
    // The half: a GPU's division may come out just under a whole number, and
    // the two sides of a wrap would then differ.
    n = wide ? n + 4194304.0 : n - cells * floor((n + 0.5) / cells);
    float3 w = lerp(1 - f, f, c);
    v += w.x * w.y * w.z * ((hash(uint3(n) + uint3(0, 0, 65536u * (uint)level)) & 65535u) / 65535.0);
  }
  return v * 9;
}
float2 shift (float number) {
  uint h = hash(uint3((uint)number, 77u, 5u));
  return float2(h & 1023u, (h >> 10u) & 1023u) / 1024.0;
}

Texel texel (float layer, int level, float2 moved, float2 p, float2 offset, float2 dx, float2 dy) {
  float2 k = TURN[level];
  float3 uv = float3(times(k, p / PERIOD) + frac(times(k, offset / PERIOD)) + moved, layer);
  // Blades of grass tens of metres long, seen from a height, are wrong:
  // what grows is blurred into patches where its tiles are enlarged.
  float soft = layer <= 2 ? PERIOD * exp2(-4 * saturate((5 - level) * 0.8)) : PERIOD;
  dx = times(k, dx / soft);
  dy = times(k, dy / soft);
  Texel t;
#ifdef NOVA_COUNT
  samples += 2;
#endif
  t.colour = _Albedo.SampleGrad(sampler_Albedo, uv, dx, dy);
  float2 n = _Normal.SampleGrad(sampler_Normal, uv, dx, dy).xy * 2 - 1;
  // Back from the texture's turn to the ground's axes.
  t.slope = times(float2(k.x, -k.y) / PER[level], n);
  return t;
}

// Light and dark beds, one over the other, by height: -1 to 1, of no scale
// smaller than a few pixels.
float beds (float height, float pixel) {
  static const float THICK[3] = { 330, 97, 31 }, MUCH[3] = { 0.40, 0.35, 0.25 };
  float sum = 0;
  for (int k = 0; k < 3; k++) {
    float x = height / THICK[k], low = floor(x);
    float a = (hash(uint3((uint)(low + 65536.0), 31u, (uint)k)) & 1023u) / 511.5 - 1;
    float b = (hash(uint3((uint)(low + 65537.0), 31u, (uint)k)) & 1023u) / 511.5 - 1;
    sum += MUCH[k] * lerp(a, b, smoothstep(0.55, 1, x - low)) * saturate(THICK[k] / max(4 * pixel, 1e-3) - 1);
  }
  return sum;
}

struct Position { float3 at, dx, dy, planes, offset; };

// One layer at one scale: colour with height in alpha, and the lean of its
// normal in object space.
void layer_at (float layer, int level, float2 moved, Position p, float share, inout float4 colour, inout float3 lean) {
  Texel t;
  [branch] if (p.planes.x > 0) {
    t = texel(layer, level, moved, p.at.yz, p.offset.yz, p.dx.yz, p.dy.yz);
    colour += t.colour * (share * p.planes.x);
    lean.yz += t.slope * (share * p.planes.x);
  }
  [branch] if (p.planes.y > 0) {
    t = texel(layer, level, moved, p.at.zx, p.offset.zx, p.dx.zx, p.dy.zx);
    colour += t.colour * (share * p.planes.y);
    lean.zx += t.slope * (share * p.planes.y);
  }
  [branch] if (p.planes.z > 0) {
    t = texel(layer, level, moved, p.at.xy, p.offset.xy, p.dx.xy, p.dy.xy);
    colour += t.colour * (share * p.planes.z);
    lean.xy += t.slope * (share * p.planes.z);
  }
}

struct Ground { float3 albedo, normal, up; };

Ground ground (v2f i) {
  Ground g;
  float3 n = normalize(i.normal);
  g.up = normalize(_Up.xyz * max(_Up.w, 1) + i.at);

  // What it is made of. Steep ground is rock.
  float w[8] = { i.w0.x, i.w0.y, i.w0.z, i.w0.w, i.w1.x, i.w1.y, i.w1.z, i.w1.w };
  float sum = 1e-5;
  int j;
  for (j = 0; j < 8; j++) sum += w[j];
  float upright = dot(n, g.up);
  float rock = smoothstep(_RockSlope.x, _RockSlope.y, upright) * (1 - _DarkRock * i.w1.w);
  float3 colours[8];
  for (j = 0; j < 8; j++) colours[j] = _Palette[j].rgb;
  // The steeper rock is, the darker (nova_terrain::bake, for the globe too).
  colours[4] *= lerp(1, _RockShade.z, smoothstep(_RockShade.x, _RockShade.y, upright));
  for (j = 0; j < 8; j++) w[j] = w[j] / sum * (1 - rock);
  w[4] += rock;

  // The two that count most are textured, less the third's share, so that
  // nothing jumps where one takes another's place.
  float3 tint = 0;
  float first = -1, second = -1, third = 0;
  int a = 0, b = 0;
  for (j = 0; j < 8; j++) {
    tint += w[j] * colours[j];
    if (w[j] > first) { third = second; second = first; b = a; first = w[j]; a = j; }
    else if (w[j] > second) { third = second; second = w[j]; b = j; }
    else third = max(third, w[j]);
  }
  float2 pair = max(float2(first, second) - max(third, 0), 0) + float2(1e-4, 0);
  float both = pair.x + pair.y;
  pair /= both;

  Position p;
  p.at = i.at;
  p.dx = ddx(i.at);
  p.dy = ddy(i.at);
  p.offset = _TexOffset.xyz;
  p.planes = max(abs(n) - 0.35, 0);
  p.planes *= p.planes;
  p.planes /= p.planes.x + p.planes.y + p.planes.z;

  // Tiles grow with distance: from an eighth to a half as wide as they are far.
  float away = distance(_WorldSpaceCameraPos, i.world);
  float x = clamp(log2(max(away, 0.1) / 8) / log2(5.0), -1, 5);
  float fine = FINEST - 1 - x;
  int level = min((int)floor(fine), FINEST);
  float finer = smoothstep(0.25, 0.75, fine - level);
  // Four candidates, two scales with two shifts each. The two that count most
  // are drawn, less the third's share.
  float4 share = 0, number = 0;
  float patchy = 0;
  int s;
  for (s = 0; s < 2; s++) {
    float part = s == 0 ? 1 - finer : finer;
    [branch] if (part > 0) {
      float v = field(level + s, p.at, p.offset), low = floor(v);
      float high = smoothstep(0.25, 0.75, v - low);
      patchy += part * (v / 9 - 0.5);
      if (s == 0) { share.xy = part * float2(1 - high, high); number.xy = float2(low, low + 1); }
      else { share.zw = part * float2(1 - high, high); number.zw = float2(low, low + 1); }
    }
  }
  float top = -1, next = -1, rest = 0;
  int ta = 0, tb = 0;
  for (s = 0; s < 4; s++) {
    if (share[s] > top) { rest = next; next = top; tb = ta; top = share[s]; ta = s; }
    else if (share[s] > next) { rest = next; next = share[s]; tb = s; }
    else rest = max(rest, share[s]);
  }
  float2 taps = max(float2(top, next) - max(rest, 0), 0) + float2(1e-4, 0);
  taps /= taps.x + taps.y;
#ifdef NOVA_ONE_TAP
  taps = float2(1, 0);
#endif

  float4 ca = 0, cb = 0;
  float3 la = 0, lb = 0;
  // Two materials may share a texture.
  bool same = _LayerOf[a] == _LayerOf[b];
  for (s = 0; s < 2; s++) {
    int t = s == 0 ? ta : tb;
    float part = s == 0 ? taps.x : taps.y;
    [branch] if (part > 0) {
      int l = level + (t >> 1);
      float2 moved = shift(number[t]);
      layer_at(_LayerOf[a], l, moved, p, part, ca, la);
      [branch] if (pair.y > 0 && !same) layer_at(_LayerOf[b], l, moved, p, part, cb, lb);
    }
  }

  if (same) { cb = ca; lb = la; }

  // The higher of the two shows through: grass between stones.
  float2 tall = pair + 0.5 * float2(ca.a, cb.a) * (pair > 0);
  float2 shown = max(tall - (max(tall.x, tall.y) - 0.25), 0) * (pair > 0);
  shown /= shown.x + shown.y;
  // Blended edges only near; far away their mean is what is seen.
  shown = lerp(pair, shown, saturate(1.5 - x * 0.5));
  tint = max(tint + (shown.x - pair.x) * both * (colours[a] - colours[b]), 0);

  float fades = smoothstep(200000, 30000, away);
  float3 detail = ca.rgb * shown.x + cb.rgb * shown.y;
  float rocky = saturate(shown.x * (_LayerOf[a] == 4) + shown.y * (_LayerOf[b] == 4));
  // Rock's grain is even, and from afar only mottles what the shape shows.
  // What grows is one tone from a height: its blades are not to be seen, nor
  // patches wider than a wood.
  float grown = 1 - saturate(shown.x * (_LayerOf[a] <= 2) + shown.y * (_LayerOf[b] <= 2)) * smoothstep(0.8, 3.2, x) * 0.85;
  detail = 1 + (detail * 2 - 1) * (grown * _Detail * fades * (1 - lerp(0.1, 0.16, rocky) * max(x, 0)));
  // Lighter and darker by the patch, half a tile wide: one even grey has no
  // scale. In a face, by its beds.
  detail *= exp2(grown * patchy * lerp(0.4, lerp(1.3, 0.4, saturate(x / 3)), rocky) * _Detail * fades);
  float faced = _Beds * rocky * smoothstep(0.86, 0.6, upright);
  [branch] if (faced > 0) {
    float rise = dot(i.at, _Up.xyz);
    float height = _Up.w - _PlanetRadius + rise + (dot(i.at, i.at) - rise * rise) / (2 * _PlanetRadius);
    float pixel = max(abs(dot(p.dx, _Up.xyz)), abs(dot(p.dy, _Up.xyz)));
    // They lie a little aslant.
    detail *= exp2(0.75 * beds(height + 28 * field(0, p.at, p.offset), pixel) * faced * _Detail * fades);
  }
  g.albedo = LinearToGammaSpace(tint) * max(detail, 0);
  float3 lean = (la * shown.x + lb * shown.y) * (lerp(0.85, 1.4, rocky) * _NormalStrength * fades / (1 + lerp(0.35, 0.15, rocky) * max(x, 0)));
  // No axis' texture may tip the ground along that axis's own normal.
  lean -= n * dot(lean, n);
  g.normal = normalize(n + lean);
  return g;
}

// The share of the light from the ground that the haze takes on its way.
float haze (v2f i, out float3 up) {
  float3 eye = mul(unity_WorldToObject, float4(_WorldSpaceCameraPos, 1)).xyz;
  float3 centre = _Up.xyz * _Up.w;
  float from = length(centre + eye) - _PlanetRadius, to = length(centre + i.at) - _PlanetRadius;
  up = normalize(centre + i.at);
  float h = max(_HazeScaleHeight, 1);
  float a = exp(-max(from, 0) / h), b = exp(-max(to, 0) / h);
  float climb = (to - from) / h;
  float mean = abs(climb) < 0.01 ? 0.5 * (a + b) : (a - b) / climb;
  return 1 - exp(-_HazeDensity * max(mean, 0) * distance(eye, i.at));
}

// The Sun is behind the planet, whatever a slope faces. From a height the
// horizon, taken to be at altitude 0, is lower.
float risen (float3 at, float3 up, float3 sun) {
  float high = max(length(_Up.xyz * _Up.w + at) - _PlanetRadius, 0);
  float dip = sqrt(high * (2 * _PlanetRadius + high)) / max(_PlanetRadius + high, 1);
  return smoothstep(-0.06, 0.04, dot(up, sun) + dip);
}

float4 base (v2f i) : SV_Target {
  Ground g = ground(i);
  float3 n = UnityObjectToWorldNormal(g.normal), up = UnityObjectToWorldNormal(g.up);
  float3 sun = _WorldSpaceLightPos0.xyz;
  UNITY_LIGHT_ATTENUATION(lit, i, i.world);
  float3 light = _LightColor0.rgb * (max(dot(n, sun), 0) * lit * risen(i.at, up, sun));
  light += max(ShadeSH9(float4(n, 1)), 0);
#ifdef VERTEXLIGHT_ON
  light += Shade4PointLights(unity_4LightPosX0, unity_4LightPosY0, unity_4LightPosZ0,
    unity_LightColor[0].rgb, unity_LightColor[1].rgb, unity_LightColor[2].rgb, unity_LightColor[3].rgb,
    unity_4LightAtten0, i.world, n);
#endif
#ifdef NOVA_COUNT
  return float4(samples / 32, 0, 0, 1);
#endif
  float3 c = g.albedo * light;
  [branch] if (_HazeDensity > 0) {
    float3 hup;
    float k = haze(i, hup);
    float3 glow = _HazeColour.rgb * (_LightColor0.rgb * saturate(dot(up, sun) * 2 + 0.2));
    c = lerp(c, glow, k);
  }
  return float4(c, _Opacity);
}

float4 add (v2f i) : SV_Target {
  Ground g = ground(i);
  float3 n = UnityObjectToWorldNormal(g.normal), up = UnityObjectToWorldNormal(g.up);
  float3 to = normalize(UnityWorldSpaceLightDir(i.world));
  UNITY_LIGHT_ATTENUATION(lit, i, i.world);
  if (_WorldSpaceLightPos0.w == 0) lit *= risen(i.at, up, to);
  float3 c = g.albedo * _LightColor0.rgb * (max(dot(n, to), 0) * lit);
  [branch] if (_HazeDensity > 0) {
    float3 hup;
    c *= 1 - haze(i, hup);
  }
  return float4(c * _Opacity, 0);
}
#endif
