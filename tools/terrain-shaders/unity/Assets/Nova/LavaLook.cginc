// What molten rock looks like, near and far: Lava.shader draws it on the
// ground's own patches, LavaRibbon.shader as a line from far away. Both ask
// here, so that one gives way to the other unseen.
#ifndef NOVA_LAVA_LOOK
#define NOVA_LAVA_LOOK

#include "UnityCG.cginc"
#include "Lighting.cginc"

sampler2D _Crust, _Relief;
// _Clock x: LavaTime.Flow; yz: cosine and sine of LavaTime.Lake.
float4 _Clock;
float4 _HazeColour;
float3 _East, _North;
float _Slant, _NearEnds, _PlanetRadius, _HazeDensity, _HazeScaleHeight;

// A texture's width, m; LavaTime.PeriodS, LavaTime.Periods.
#define LAVA_TILE 44.0
#define PERIOD_S 5.0
#define PERIODS 128.0
// The patches' lava gives way to the ribbon between these distances, m: the
// ribbon is whole before the patches begin to fade.
#define NEAR_FROM 1200.0
#define NEAR_MID 1700.0
#define NEAR_TO 2300.0

#ifdef NOVA_COUNT
static float samples = 0;
#define SAMPLED samples++
#else
#define SAMPLED
#endif

struct Skin {
  // 1: bare melt, 0: cold. Where cracks are thinner than a pixel, `open` is
  // the share of it that is so hot, and the rest is as warm as `plates`.
  float heat, plates, open;
  // The skin's slope east and north; its height; light and dark.
  float2 slope;
  float height, grain;
};

float2 shift (float n, float k) {
  return frac(sin(float2(n * 12.9898 + k * 78.233, n * 39.346 + k * 11.135) + 1.7) * 4373.5453);
}

// The share of lava under plates, by the library's crust: even new, fast lava
// is mostly dark.
float cover_of (float crust) { float bare = 1 - saturate(crust); return 1 - 0.60 * bare * bare * bare; }

// How much c.r grows in a texture's width (LavaCrust.shader's plates, 9 of them);
// its mean, about; how a crack dims with a pixel's width (LavaTests holds the
// light to what it is near).
#define CRACKS (9 * 2.4)
#define CRACK_FAR 0.5
#define CRACK_DIM 0.3

// Two skins, one going over into the other.
Skin over_to (Skin a, Skin b, float w) {
  a.heat = lerp(a.heat, b.heat, w);
  a.plates = lerp(a.plates, b.plates, w);
  a.open = lerp(a.open, b.open, w);
  a.slope = lerp(a.slope, b.slope, w);
  a.height = lerp(a.height, b.height, w);
  a.grain = lerp(a.grain, b.grain, w);
  return a;
}

// One laying of the skin. `crust`: the share of it that is under plates.
Skin skin_at (float2 uv, float2 dx, float2 dy, float crust, float blur) {
  Skin s;
  SAMPLED; SAMPLED;
  float4 c = tex2Dgrad(_Crust, uv, dx, dy), r = tex2Dgrad(_Relief, uv, dx, dy);
  float soft = 0.05 + 0.5 * blur;
  // Bare where no plate has formed yet.
  float plate = smoothstep(crust + soft, crust - soft, c.g);
  float wide = lerp(0.36, 0.13, crust);
  // What a pixel covers either way, as c.r counts: over so much it is a mean,
  // that is nowhere as low as in a crack. A crack is then drawn as wide as the
  // pixel, and as much dimmer.
  float over = min(CRACK_FAR, max(0.5 * CRACKS * sqrt(max(dot(dx, dx), dot(dy, dy))) - 0.04, 0));
  float crack = smoothstep(wide * (1 + blur) + over, wide * (0.35 - 0.35 * blur) + 0.1 * over, c.r + 0.12 * (r.a - 0.5));
  float fine = smoothstep(0.16, 0.03, c.b) * (1 - crust) * (1 - blur);
  float melt = 0.92 + 0.45 * (r.b - 0.5) + 0.16 * (c.a - 0.5) - 0.12 * crust;
  float cold = 0.06 + (0.40 * exp(-6 * c.r) + 0.10 * c.a + 0.30 * fine) * (1 - 0.72 * crust);
  s.heat = lerp(melt, cold, plate * (1 - crack));
  s.plates = lerp(melt, cold, plate);
  s.open = 0.675 * wide / (0.675 * wide + CRACK_DIM * over);
  s.slope = (r.rg - 0.5) * lerp(0.6, 1.6, plate);
  s.height = r.b;
  s.grain = (c.g - 0.5) * 0.5 + (r.b - 0.5) * 0.9;
  return s;
}

// What a pixel covers of level ground, east and north, m: so wide across the
// way to the eye, longer along it. KSP forces every texture to nine samples
// along a slant or more; it is told of a pixel no longer than _Slant of its
// widths, but broader. `n`: up from the surface. Its length.
float pixel_on (float3 to, float3 n, float away, out float2 dx, out float2 dy) {
  float wide = away * 2 / (abs(UNITY_MATRIX_P._m11) * _ScreenParams.y), long_m = wide / max(abs(dot(to, n)), 0.004);
  float3 aside = cross(n, abs(dot(to, n)) < 0.9999 ? to : n.yzx);
  aside /= length(aside);
  float3 along = cross(n, aside) * long_m;
  aside *= max(wide, long_m / _Slant);
  dx = float2(dot(aside, _East), dot(aside, _North));
  dy = float2(dot(along, _East), dot(along, _North));
  return long_m;
}

// One laying of a flow's skin, `t` since the first.
Skin laid (float2 q, float2 dx, float2 dy, float2 pace, float crust, float blur, float t, float k) {
  float n = floor(t);
  float2 moved = q - pace * (PERIOD_S * (t - n - 0.5)), other = shift(n - PERIODS * floor(n / PERIODS), k);
  SAMPLED;
  // Wide stretches, thick and thin, are carried too.
  float streak = tex2Dgrad(_Crust, moved / 270 + other.yx, dx / 270, dy / 270).a;
  return skin_at(moved / LAVA_TILE + other, dx / LAVA_TILE, dy / LAVA_TILE, saturate(crust + 0.55 * (streak - 0.5)), blur);
}

// The skin of a flow at a place `q` east and north of the lake's middle, m,
// that is carried with it at `pace`, m/s. By place and not by how far down
// the flow it is: that means nothing between two streams that meet, and the
// skin would be smeared. The pattern is moved with the flow for a while,
// then laid anew: two layings half a period apart, each seen only about the
// middle of its own, where it is not yet drawn out by the flow's going
// faster in one place than in another. Not everywhere at once: when is a
// matter of place, but hardly within a plate, or that would stretch it too.
Skin flowing (float2 q, float2 dx, float2 dy, float2 pace, float crust, float blur) {
  SAMPLED;
  float t = _Clock.x + tex2Dgrad(_Crust, q / 900 + 0.37, dx / 900, dy / 900).a;
  float w = saturate((0.7 - abs(2 * frac(t) - 1)) / 0.4);
  Skin a = (Skin)0, b = (Skin)0;
  [branch] if (w > 0) a = laid(q, dx, dy, pace, crust, blur, t, 0);
  [branch] if (w < 1) b = laid(q, dx, dy, pace, crust, blur, t + 0.5, 1);
  // Plate by plate, not all through each other; but one that is laid anew is
  // not there at all.
  return over_to(b, a, smoothstep(0.1, 0.9, w + 1.6 * w * (1 - w) * (a.grain - b.grain)));
}

// The lake's, at a place about its middle: wide plates that turn as one, with
// bright seams between them, and torn open where they meet the shore.
Skin standing (float2 q, float2 dx, float2 dy, float edge, float crust, float blur) {
  float2 turned = float2(q.x * _Clock.y + q.y * _Clock.z, q.y * _Clock.y - q.x * _Clock.z);
  dx = float2(dx.x * _Clock.y + dx.y * _Clock.z, dx.y * _Clock.y - dx.x * _Clock.z);
  dy = float2(dy.x * _Clock.y + dy.y * _Clock.z, dy.y * _Clock.y - dy.x * _Clock.z);
  SAMPLED;
  // Where the seams are open now.
  float open = tex2Dgrad(_Crust, q / 420 + float2(_Clock.x * 3 / PERIODS, 0), dx / 420, dy / 420).a;
  float shore = exp(-max(edge, 0) / 5);
  Skin s = skin_at(turned / (4.5 * LAVA_TILE), dx / (4.5 * LAVA_TILE), dy / (4.5 * LAVA_TILE), saturate(1.03 - 0.32 * smoothstep(0.55, 0.85, open) - 0.35 * shore), blur);
  SAMPLED;
  float4 r = tex2Dgrad(_Relief, turned / LAVA_TILE, dx / LAVA_TILE, dy / LAVA_TILE);
  s.slope = s.slope * 0.4 + (r.rg - 0.5);
  s.grain += (r.b - 0.5) * 0.8;
  return s;
}

// Its light: dark red, orange, yellow. The eye opens at night.
float3 glow (float heat, float night) {
  float h = max(heat, 0);
  float3 e = float3(2.7 * h * h, 1.25 * h * h * h * h, 0.42 * pow(h, 8)) * lerp(0.95, 2.1, night);
  // Rolled off as film does, so that hot rock is yellow and not white.
  return 1 - exp(-e);
}
// The mean light of a skin too far to see its plates (LavaTests holds it to
// theirs), and the share of it that is bare.
float bare_of (float crust) { return 0.21 + 1 - cover_of(crust); }
float3 bare_glow (float bare, float night) { return lerp(glow(0.12, night), glow(0.70, night), bare); }
float3 far_glow (float crust, float night) { return bare_glow(bare_of(crust), night); }
// The lake's plates are wide: less of it is bare than of any flow.
#define LAKE_BARE 0.18

// The Sun's way (object). KSP puts it out at night, and there is none then.
float3 to_sun (float3 up) {
  float3 s = mul((float3x3)unity_WorldToObject, _WorldSpaceLightPos0.xyz);
  float l = length(s);
  return l > 1e-9 ? s / l : -up;
}
float night_of (float3 up, float3 sun) { return 1 - smoothstep(-0.12, 0.12, dot(up, sun)); }

// What is seen of a skin: rock in the Sun, and what it gives off.
float3 seen (Skin s, float3 n, float3 up, float3 sun, float3 to, float night, float3 ambient) {
  float3 beam = _LightColor0.rgb * smoothstep(-0.06, 0.04, dot(up, sun));
  float hot = lerp(saturate(s.plates * 1.6 - 0.3), saturate(s.heat * 1.6 - 0.3), s.open);
  // Fresh crust is glass: it shines like dull metal.
  float rock = 0.105 + 0.07 * s.grain;
  float shine = pow(saturate(dot(n, normalize(sun + to))), 18) * 0.20;
  float3 c = (rock * (max(dot(n, sun), 0) * beam + ambient) + shine * beam) * float3(1, 0.98, 0.98) * (1 - hot);
  return c + lerp(glow(s.plates, night), glow(s.heat, night), s.open) * (1 - 0.5 * c);
}

// The ground's haze (NovaTerrain.cginc) between two heights so far apart.
float haze (float from, float to, float away) {
  float h = max(_HazeScaleHeight, 1), a = exp(-max(from, 0) / h), b = exp(-max(to, 0) / h), climb = (to - from) / h;
  float mean = abs(climb) < 0.01 ? 0.5 * (a + b) : (a - b) / climb;
  return 1 - exp(-_HazeDensity * max(mean, 0) * away);
}
float3 haze_colour (float3 up, float3 sun) { return _HazeColour.rgb * (_LightColor0.rgb * saturate(dot(up, sun) * 2 + 0.2)); }

// KSP's camera for what is near draws over the other's picture: what is seen
// through is left to it, or it would be there twice (Sea.cginc).
void once (float in_front) { if (_ProjectionParams.y > 10) clip(in_front - _NearEnds * 0.9998); }
#endif
