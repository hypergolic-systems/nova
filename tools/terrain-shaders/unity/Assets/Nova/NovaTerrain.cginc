// The two lit passes of Nova/Terrain. The interface is in Terrain.shader.
#ifndef NOVA_TERRAIN_INCLUDED
#define NOVA_TERRAIN_INCLUDED

#include "UnityCG.cginc"
#include "Lighting.cginc"
#include "AutoLight.cginc"
// Every texture sample says so, for Hidden/NovaCount.
#ifdef NOVA_COUNT
static float samples = 0;
#define TAKES(n) samples += n;
#else
#define TAKES(n)
#endif
#include "Relief.cginc"
#include "Air.cginc"
#include "CraftShadow.cginc"

UNITY_DECLARE_TEX2DARRAY(_Albedo);
UNITY_DECLARE_TEX2DARRAY(_Normal);
sampler3D _Noise;
float4 _Palette[8];
float _LayerOf[8];
float4 _TexOffset, _Up, _RockSlope, _RockShade, _HazeColour;
float _Beds, _DarkRock, _Morph, _PlanetRadius, _Detail, _NormalStrength, _Opacity, _HazeDensity, _HazeScaleHeight;

#include "Cover.cginc"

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
  // Shares, which sum to 1.
  float4 w0 : TEXCOORD0;
  float4 w1 : TEXCOORD1;
  // w: how much more air the Sun's light comes through than at noon.
  float4 at : TEXCOORD2;
  float3 normal : TEXCOORD3;
  float3 world : TEXCOORD4;
  UNITY_LIGHTING_COORDS(5, 6)
  // The mean colour of all but material 4, linear, times their share.
  // w: how much of the Sun is up.
  float4 tint : TEXCOORD7;
  // air_between the eye and here.
  float4 air : TEXCOORD8;
};

// Under water, the share of the light from the ground that the water takes on
// its way.
float haze (float3 at) {
  float3 eye = mul(unity_WorldToObject, float4(_WorldSpaceCameraPos, 1)).xyz;
  float3 centre = _Up.xyz * _Up.w;
  float from = length(centre + eye) - _PlanetRadius, to = length(centre + at) - _PlanetRadius;
  float h = max(_HazeScaleHeight, 1);
  float a = exp(-max(from, 0) / h), b = exp(-max(to, 0) / h);
  float climb = (to - from) / h;
  float mean = abs(climb) < 0.01 ? 0.5 * (a + b) : (a - b) / climb;
  return 1 - exp(-_HazeDensity * max(mean, 0) * distance(eye, at));
}

// The Sun is behind the planet, whatever a slope faces. From a height the
// horizon, taken to be at altitude 0, is lower.
float risen (float3 at) {
  if (_WorldSpaceLightPos0.w != 0) return 1;
  float3 up = normalize(_Up.xyz * _Up.w + at), sun = mul((float3x3)unity_WorldToObject, _WorldSpaceLightPos0.xyz);
  float high = max(length(_Up.xyz * _Up.w + at) - _PlanetRadius, 0);
  float dip = sqrt(high * (2 * _PlanetRadius + high)) / max(_PlanetRadius + high, 1);
  return smoothstep(-0.06, 0.04, dot(up, sun) + dip);
}

v2f vert (appdata v) {
  v2f o;
  UNITY_INITIALIZE_OUTPUT(v2f, o);
  // Textured where it is drawn, so that a morphed edge agrees with its
  // neighbour.
  v.vertex.xyz += v.morph * _Morph;
  o.pos = UnityObjectToClipPos(v.vertex);
  float sum = dot(v.w0, 1) + dot(v.w1, 1) + 1e-5;
  o.w0 = v.w0 / sum;
  o.w1 = v.w1 / sum;
  o.tint.rgb = o.w0.x * _Palette[0].rgb + o.w0.y * _Palette[1].rgb + o.w0.z * _Palette[2].rgb + o.w0.w * _Palette[3].rgb
    + o.w1.y * _Palette[5].rgb + o.w1.z * _Palette[6].rgb + o.w1.w * _Palette[7].rgb;
  o.at.xyz = v.vertex.xyz;
  // Both change little across a triangle.
  float3 centre = _Up.xyz * _Up.w, eye = mul(unity_WorldToObject, float4(_WorldSpaceCameraPos, 1)).xyz;
  float3 sun = mul((float3x3)unity_WorldToObject, _WorldSpaceLightPos0.xyz);
  bool sunlit = _WorldSpaceLightPos0.w == 0;
  [branch] if (_HazeDensity > 0) o.air = float4(0, 0, 0, haze(v.vertex.xyz));
  else o.air = air_between(centre + eye, centre + v.vertex.xyz, sunlit ? sun : 0);
  o.at.w = sunlit ? air_low_sun(centre + v.vertex.xyz, sun, distance(eye, v.vertex.xyz)) : 0;
  o.tint.w = risen(v.vertex.xyz);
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
// Its real and imaginary part, and how many times smaller.
float3 scale (int level) {
  // Not an array: some drivers copy one for every pixel.
  float3 s = float3(1, 0, 1);
  if (level == 1) s = float3(3, 4, 5);
  if (level == 2) s = float3(-7, 24, 25);
  if (level == 3) s = float3(-117, 44, 125);
  if (level == 4) s = float3(-527, -336, 625);
  if (level == 5) s = float3(-237, -3116, 3125);
  if (level >= 6) s = float3(11753, -10296, 15625);
  return s;
}

float2 times(float2 a, float2 b) { return float2(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x); }

struct Texel { float4 colour; float2 slope; };

// A tile laid side by side would show, so each place takes the tile moved by
// one of several shifts, chosen by a smooth field in cells of half a tile:
// two shifts are blended where the field passes from one to the next. BLEND is
// where that begins, and where one scale gives way to the next: a pixel there
// costs twice as much.
#define BLEND 0.41
uint hash (uint3 v) {
  v = v * 1664525u + 1013904223u;
  v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
  v ^= v >> 16u;
  v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
  return v.x ^ v.z;
}
// The field is random numbers at whole places, blended smoothly between them:
// _Noise holds NOISE of them along each axis, one a texel, and repeats. All
// but the widest cells are a multiple of that in PERIOD.
#define NOISE 50.0
float field (int level, float per, float3 at, float3 offset) {
  float cells = 2 * per / PERIOD;
  // Wide cells are found from the planet's centre, where a few centimetres do
  // not count: they do not repeat with PERIOD. Fine ones need the wrapped
  // offset.
  if (level <= 2) offset = _Up.xyz * _Up.w;
  float3 q = offset * cells;
  float3 x = at * cells + (q - NOISE * floor(q / NOISE)) + 17 * level;
  float3 i = floor(x), f = x - i;
  TAKES(1)
  return tex3Dlod(_Noise, float4((i + f * f * (3 - 2 * f) + 0.5) / NOISE, 0)).r * 9;
}
float2 shift (float number) {
  uint h = hash(uint3((uint)number, 77u, 5u));
  return float2(h & 1023u, (h >> 10u) & 1023u) / 1024.0;
}

Texel texel (float layer, float3 scale, float2 moved, float2 p, float2 offset, float2 dx, float2 dy) {
  float2 k = scale.xy;
  float3 uv = float3(times(k, p / PERIOD) + frac(times(k, offset / PERIOD)) + moved, layer);
  dx = times(k, dx / PERIOD);
  dy = times(k, dy / PERIOD);
  Texel t;
  TAKES(1)
  t.colour = _Albedo.SampleGrad(sampler_Albedo, uv, dx, dy);
#ifdef NOVA_PLAIN
  t.slope = 0;
#else
  TAKES(1)
  float2 n = _Normal.SampleGrad(sampler_Normal, uv, dx, dy).xy * 2 - 1;
  // Back from the texture's turn to the ground's axes.
  t.slope = times(float2(k.x, -k.y) / scale.z, n);
#endif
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

// Blades of grass tens of metres long are wrong. In tiles of 20 m and more
// what grows is drawn by its clumps, bushes and crowns: grass, forest and
// steppe (layers 0 to 2) by the three of AFAR and after.
#define AFAR 11
float seen_as (float layer, int level) { return layer <= 2 && level <= 4 ? layer + AFAR : layer; }

// What of each of two grounds shows, from their shares and heights: all of
// one or the other but for an edge as wide as `soft`, and over the area
// their shares.
// Heights are 0 to 1, each as common as the next, so that the difference of
// two is over `bar` for just the share of places it should be.
float2 shares (float2 pair, float2 tall, float soft) {
  float less = min(pair.x, pair.y), bar = 1 - sqrt(2 * less);
  float over = pair.x > pair.y ? bar : -bar;
  float x = saturate(0.5 + (over + tall.x - tall.y) / soft);
  // Nothing of what has no share.
  x = lerp(pair.x, x, saturate(less * 25));
  return float2(x, 1 - x);
}

struct Position { float3 at, dx, dy, planes, offset; };

// One layer at one scale: colour with height in alpha, and the lean of its
// normal in object space.
void layer_at (float layer, int level, float3 scale, float2 moved, Position p, float share, inout float4 colour, inout float3 lean) {
  Texel t;
  layer = seen_as(layer, level);
  [branch] if (p.planes.x > 0) {
    t = texel(layer, scale, moved, p.at.yz, p.offset.yz, p.dx.yz, p.dy.yz);
    colour += t.colour * (share * p.planes.x);
    lean.yz += t.slope * (share * p.planes.x);
  }
  [branch] if (p.planes.y > 0) {
    t = texel(layer, scale, moved, p.at.zx, p.offset.zx, p.dx.zx, p.dy.zx);
    colour += t.colour * (share * p.planes.y);
    lean.zx += t.slope * (share * p.planes.y);
  }
  [branch] if (p.planes.z > 0) {
    t = texel(layer, scale, moved, p.at.xy, p.offset.xy, p.dx.xy, p.dy.xy);
    colour += t.colour * (share * p.planes.z);
    lean.xy += t.slope * (share * p.planes.z);
  }
}

struct Ground { float3 albedo, normal, up; };

Ground ground (v2f i) {
  Ground g;
  float3 n = normalize(i.normal);
  g.up = normalize(_Up.xyz * max(_Up.w, 1) + i.at.xyz);

  // What it is made of. Steep ground is rock, and the steeper the darker
  // (nova_terrain::bake, for the globe too).
  float upright = dot(n, g.up);
  float rock = smoothstep(_RockSlope.x, _RockSlope.y, upright) * (1 - _DarkRock * i.w1.w);
  float shade = lerp(1, _RockShade.z, smoothstep(_RockShade.x, _RockShade.y, upright));
  float4 grown_w = i.w0;
#ifdef NOVA_PLAIN
  // What grows there, patch by patch (Cover.cginc), until there is a relief,
  // which knows it from the land. The full shader's grounds meet by their
  // heights, and patches on top of that cannot be seen.
  [branch] if (_ReliefX.w < 1) {
    float3 across = ddx(i.at.xyz), along = ddy(i.at.xyz);
    float broad = max(length(across), length(along)), slim = min(length(across), length(along));
    cover(grown_w, i.at.xyz, _Up.xyz * _Up.w, n - g.up * upright, max(sqrt(broad * slim), 0.25 * broad));
    grown_w = lerp(grown_w, i.w0, saturate(_ReliefX.w));
    float4 other = grown_w - i.w0;
    i.tint.rgb = max(i.tint.rgb + other.x * _Palette[0].rgb + other.y * _Palette[1].rgb + other.z * _Palette[2].rgb + other.w * _Palette[3].rgb, 0);
  }
#endif
  float4 w0 = grown_w * (1 - rock), w1 = i.w1 * (1 - rock);
  w1.x += rock;
  float3 tint = i.tint.rgb * (1 - rock) + _Palette[4].rgb * (shade * w1.x);
  if (relief(i.at.xyz, n, w0, w1, tint)) {
    upright = dot(n, g.up);
    shade = lerp(1, _RockShade.z, smoothstep(_RockShade.x, _RockShade.y, upright));
  }

  // The two that count most are textured, less the third's share, so that
  // nothing jumps where one takes another's place.
  float first = w0.x, second = -1, third = 0;
  int a = 0, b = 0;
#define NEXT(share, j) \
  if (share > first) { third = second; second = first; b = a; first = share; a = j; } \
  else if (share > second) { third = second; second = share; b = j; } \
  else third = max(third, share);
  NEXT(w0.y, 1) NEXT(w0.z, 2) NEXT(w0.w, 3) NEXT(w1.x, 4) NEXT(w1.y, 5) NEXT(w1.z, 6) NEXT(w1.w, 7)
#undef NEXT
  float2 pair = max(float2(first, second) - max(third, 0), 0) + float2(1e-4, 0);
  float apart = 0.15 * (pair.x - pair.y);
  pair = max(pair + float2(apart, -apart), 0);
  float both = pair.x + pair.y;
  pair /= both;
  float3 tint_a = _Palette[a].rgb * (a == 4 ? shade : 1), tint_b = _Palette[b].rgb * (b == 4 ? shade : 1);
  float2 from;
  pair = relief_pair(pair, tint, tint_a, tint_b, from);
#ifdef NOVA_PLAIN
  // The blend stays in the colour.
  pair = float2(1, 0);
#endif
  float layer_a = _LayerOf[a], layer_b = _LayerOf[b];

  Position p;
  p.at = i.at.xyz;
  p.dx = ddx(p.at);
  p.dy = ddy(p.at);
  p.offset = _TexOffset.xyz;
  // Where two directions of texture, two materials or two tiles blend, a
  // pixel costs twice as much: the blends here are no wider than they must be
  // for no edge to show. Above 0.577 some ground would have no direction.
  p.planes = max(abs(n) - 0.5, 0);
  p.planes *= p.planes;
  p.planes /= p.planes.x + p.planes.y + p.planes.z;
  // A share this small cannot be seen.
  p.planes = max(p.planes - 0.06, 0);
  p.planes /= p.planes.x + p.planes.y + p.planes.z;

  // Tiles grow with distance: from an eighth to a half as wide as they are far.
  float away = distance(_WorldSpaceCameraPos, i.world);
  float x = clamp(log2(max(away, 0.1) / 8) / log2(5.0), -1, 5);
  float fine = FINEST - 1 - x;
  int level = min((int)floor(fine), FINEST);
  float finer = smoothstep(BLEND, 1 - BLEND, fine - level);
  float3 coarse = scale(level), close = scale(level + 1);
  // Four candidates, two scales with two shifts each: the share of each, the
  // number of its shift, and which scale. The two that count most are drawn,
  // less the third's share.
  float3 top = 0, next = 0;
  float rest = 0, patchy = 0;
#define TAP(tap) \
  if (tap.x > top.x) { rest = next.x; next = top; top = tap; } \
  else if (tap.x > next.x) { rest = next.x; next = tap; } \
  else rest = max(rest, tap.x);
  [branch] if (finer < 1) {
    float v = field(level, coarse.z, p.at, p.offset), low = floor(v), high = smoothstep(BLEND, 1 - BLEND, v - low);
    patchy += (1 - finer) * (v / 9 - 0.5);
    float3 one = float3((1 - finer) * (1 - high), low, 0), two = float3((1 - finer) * high, low + 1, 0);
    TAP(one) TAP(two)
  }
  [branch] if (finer > 0) {
    float v = field(level + 1, close.z, p.at, p.offset), low = floor(v), high = smoothstep(BLEND, 1 - BLEND, v - low);
    patchy += finer * (v / 9 - 0.5);
    float3 one = float3(finer * (1 - high), low, 1), two = float3(finer * high, low + 1, 1);
    TAP(one) TAP(two)
  }
#undef TAP
  float2 taps = max(float2(top.x, next.x) - rest, 0) + float2(1e-4, 0);
  taps /= taps.x + taps.y;
#ifdef NOVA_ONE_TAP
  taps = float2(1, 0);
#endif

  float4 ca = 0, cb = 0;
  float3 la = 0, lb = 0;
  // Two materials may share a texture.
  bool same = layer_a == layer_b;
#define DRAW(tap, part) { \
    int l = level + (int)tap.z; \
    float3 k = tap.z > 0 ? close : coarse; \
    float2 moved = shift(tap.y); \
    layer_at(layer_a, l, k, moved, p, part, ca, la); \
    [branch] if (pair.y > 0 && !same) layer_at(layer_b, l, k, moved, p, part, cb, lb); \
  }
  DRAW(top, taps.x)
#ifndef NOVA_ONE_TAP
  [branch] if (taps.y > 0) DRAW(next, taps.y)
#endif
#undef DRAW
  if (same) { cb = ca; lb = la; }

  // The higher of the two shows through: grass between stones, woods in
  // clumps up a hill, and dust into dust with no edge.
  // From very far the blend is the globe's.
  float edge = min(layer_a, layer_b) <= 2 ? 0.45 : max(layer_a == 4, layer_b == 4) ? 0.6 : 1.2;
  float2 shown = same ? pair : lerp(pair, shares(pair, float2(ca.a, cb.a), edge), smoothstep(90000, 40000, away));
#ifdef NOVA_PLAIN
  shown = pair;
  from.y = 0;
#endif
  // No more of either than the tint has of it: `pair` is set apart from the
  // shares, and what was taken beyond them left a vivid green by the beaches
  // and purple among the rocks.
  float2 has = lerp(float2(first, second), float2(from.x, 1 - from.x), saturate(_ReliefX.w));
  tint = max(tint + clamp((shown.x - from.x) * from.y * both, -has.x, max(has.y, 0)) * (tint_a - tint_b), 0);

  float fades = smoothstep(200000, 30000, away);
  float3 detail = ca.rgb * shown.x + cb.rgb * shown.y;
  float rocky = saturate(shown.x * (layer_a == 4) + shown.y * (layer_b == 4));
  float grown = saturate(shown.x * (layer_a <= 2) + shown.y * (layer_b <= 2));
  detail = 1 + (detail * 2 - 1) * (_Detail * fades * (1 - 0.05 * max(x, 0)));
  // Lighter and darker by the patch, half a tile wide: one even grey has no
  // scale. Less of it where things grow, which have scale enough. In a face, by
  // its beds.
  detail *= exp2(patchy * lerp(lerp(0.4, 0.2, grown), lerp(1.3, 0.4, saturate(x / 3)), rocky) * _Detail * fades);
  float faced = _Beds * rocky * smoothstep(0.86, 0.6, upright);
  [branch] if (faced > 0) {
    float rise = dot(p.at, _Up.xyz);
    float height = _Up.w - _PlanetRadius + rise + (dot(p.at, p.at) - rise * rise) / (2 * _PlanetRadius);
    float pixel = max(abs(dot(p.dx, _Up.xyz)), abs(dot(p.dy, _Up.xyz)));
    // They lie a little aslant.
    detail *= exp2(0.75 * beds(height + 28 * field(0, 1, p.at, p.offset), pixel) * faced * _Detail * fades);
  }
  // Last, for a relief has the ground's own colours.
  [branch] if (_LawnAt.w > 0 && w0.x > 0) tint *= lerp(1, lawn(_Up.xyz * _Up.w + i.at.xyz), w0.x);
  g.albedo = LinearToGammaSpace(tint) * max(detail, 0);
  float3 lean = (la * shown.x + lb * shown.y) * (lerp(0.85, 1.4, rocky) * _NormalStrength * fades / (1 + lerp(0.35, 0.12, max(rocky, grown)) * max(x, 0)));
  // No axis' texture may tip the ground along that axis's own normal.
  lean -= n * dot(lean, n);
  g.normal = normalize(n + lean);
  return g;
}

float4 base (v2f i) : SV_Target {
  Ground g = ground(i);
  float3 n = mul((float3x3)unity_ObjectToWorld, g.normal), up = mul((float3x3)unity_ObjectToWorld, g.up);
  float3 sun = _WorldSpaceLightPos0.xyz;
  UNITY_LIGHT_ATTENUATION(lit, i, i.world);
  [branch] if (_NovaShadow.x > 0 && dot(n, sun) > 0) lit = min(lit, craft_shadow(i.world));
  float3 light = _LightColor0.rgb * (max(dot(n, sun), 0) * lit * i.tint.w);
  [branch] if (_AirShape.w > 0) light *= sunlight_through(i.at.w);
  // KSP's is the same from every side; what this leaves out of ShadeSH9 is 0.
  light += max(LinearToGammaSpace(SHEvalLinearL0L1(float4(n, 1))), 0);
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
    float3 glow = _HazeColour.rgb * (_LightColor0.rgb * saturate(dot(up, sun) * 2 + 0.2));
    c = lerp(c, glow, i.air.w);
  } else [branch] if (_AirShape.w > 0) c = through_air(c, i.air, 1);
  return float4(c, _Opacity);
}

float4 add (v2f i) : SV_Target {
  Ground g = ground(i);
  float3 n = mul((float3x3)unity_ObjectToWorld, g.normal);
  float3 to = normalize(UnityWorldSpaceLightDir(i.world));
  UNITY_LIGHT_ATTENUATION(lit, i, i.world);
  float3 c = g.albedo * _LightColor0.rgb * (max(dot(n, to), 0) * lit * i.tint.w);
  c *= _HazeDensity > 0 ? 1 - i.air.w : exp2(-_AirLoss.xyz * i.air.w);
  return float4(c * _Opacity, 0);
}
#endif
