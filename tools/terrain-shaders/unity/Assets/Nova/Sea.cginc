// Nova/Sea. The interface is in Sea.shader; the waves are SeaWaves.cs's.
#ifndef NOVA_SEA_INCLUDED
#define NOVA_SEA_INCLUDED

#include "UnityCG.cginc"
#include "Lighting.cginc"

sampler2D _Swell, _Chop, _Ripple, _Lace;
float4 _Swell_TexelSize, _Chop_TexelSize;
float4 _Lay[3];
float4 _Sun, _Reach, _Rough, _TexOffset, _Up, _HazeColour;
float3 _Deep, _Shallow, _Clear, _Sky, _Below;
float _Slant, _NearEnds, _Samples, _Inside, _Surf, _Morph, _Above, _Skirts, _PlanetRadius, _Opacity, _HazeDensity, _HazeScaleHeight;

#define PERIOD 12500.0

#ifdef NOVA_COUNT
float _Show;
static float samples = 0;
#define SAMPLED samples++
#else
#define SAMPLED
#endif

struct appdata {
  float4 vertex : POSITION;
  float3 normal : NORMAL;
  float3 morph : TEXCOORD2;
  float3 lean : TEXCOORD3;
  uint id : SV_VertexID;
};
struct v2f {
  float4 pos : SV_POSITION;
  // On the level sea; how high the water stands over it there.
  float4 flat : TEXCOORD0;
  // The ground above the level, and how steep it is; more than 0 on a skirt;
  // how far in front of the camera.
  float4 bed : TEXCOORD1;
  // The sky low and high as seen, there; the eye above the level; the wide
  // gusts, where vertices are close enough to carry them.
  float4 low : TEXCOORD2;
  float4 top : TEXCOORD3;
};

float2 times (float2 a, float2 b) { return float2(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x); }
float length2 (float3 v) { return dot(v, v); }

// Above the level, exact to single precision of the height itself and not of
// the planet's radius.
float altitude (float3 at) {
  float w = _Up.w, more = 2 * w * dot(at, _Up.xyz) + dot(at, at);
  return _Above + more / (w + sqrt(max(w * w + more, 0)));
}
float3 up_at (float3 at) { return normalize(_Up.xyz * _Up.w + at); }

// SeaWaves.Planes, SeaWaves.Share.
float3 planes_of (float3 up) {
  float3 p = max(abs(up) - 0.5, 0);
  p -= min(p.x, min(p.y, p.z));
  p *= p;
  float square = dot(p, p);
  return square > 0 ? p / sqrt(square) : float3(1, 0, 0);
}
// Of a tile laid twice the second lay is on the heavier plane alone, and the
// less the nearer the two planes are, whose waves are two lays anyway: where
// they exchange places it is nothing. The squares of all still sum to 1.
struct Lays { float3 first, second; };
Lays lays_of (float3 planes, bool twice) {
  Lays l;
  l.first = planes;
  l.second = float3(0, 0, 0);
  if (twice) {
    float most = max(planes.x, max(planes.y, planes.z));
    float3 heaviest = step(most, planes);
    l.first = lerp(planes, 0.70711, heaviest);
    // Nothing, and not next to it, where the two are the same.
    l.second = heaviest * sqrt(max(most * most - 0.50001, 0));
  }
  return l;
}
float3 shares (float depth) {
  depth = max(depth, 0);
  return float3((0.12 + 0.88 * saturate(depth / 18)) * (0.75 + 0.5 * saturate(depth / 300)),
    0.30 + 0.70 * saturate(depth / 5), 0.55 + 0.45 * saturate(depth / 2));
}

// ---- The surface's height, for vertices
//
// As much of the waves as vertices so far apart can carry: farther off the
// ground's patches are wider cells, about a 54th of the distance. The mip
// goes by the distance and not by the patch, so that two patches that meet
// agree.
float lod (float away, float4 texel, float2 lay) {
  float cell = max(2.5, away / 40);
  return log2(max(cell * 1.6 * texel.z * length(lay) / PERIOD, 1));
}
float height_on (sampler2D tile, float2 lay, float2 at, float2 offset, float mip) {
  return tex2Dlod(tile, float4(times(lay, at / PERIOD) + frac(times(lay, offset / PERIOD)), 0, mip)).x;
}
float height_of (sampler2D tile, float4 lay, float4 texel, float3 at, Lays l, float away) {
  float mip = lod(away, texel, lay.xy), h = 0;
  float3 o = _TexOffset.xyz;
  if (mip > 6.5) return 0;
  if (l.first.x > 0) h += l.first.x * height_on(tile, lay.xy, at.yz, o.yz, mip);
  if (l.first.y > 0) h += l.first.y * height_on(tile, lay.xy, at.zx, o.zx, mip);
  if (l.first.z > 0) h += l.first.z * height_on(tile, lay.xy, at.xy, o.xy, mip);
  if (l.second.x > 0) h += l.second.x * height_on(tile, lay.zw, at.yz, o.yz, mip);
  if (l.second.y > 0) h += l.second.y * height_on(tile, lay.zw, at.zx, o.zx, mip);
  if (l.second.z > 0) h += l.second.z * height_on(tile, lay.zw, at.xy, o.xy, mip);
  return h;
}

// From 0 to 1, in cells of `cell` m about the planet's centre.
float4 hash (uint4 v) {
  v ^= v >> 15u; v *= 0x2C1B3C6Du;
  v ^= v >> 12u; v *= 0x297A2D39u;
  return ((v ^ (v >> 15u)) & 65535u) / 65535.0;
}
float wide (float3 at, float cell) {
  float3 x = (_Up.xyz * _Up.w + at) / cell + 4096, c = floor(x), f = x - c;
  f = f * f * (3 - 2 * f);
  uint3 lo = uint3(c) * uint3(0x9E3779B1u, 0x85EBCA77u, 0xC2B2AE3Du), hi = lo + uint3(0x9E3779B1u, 0x85EBCA77u, 0xC2B2AE3Du);
  uint4 square = uint4(lo.x, hi.x, lo.x, hi.x) + uint4(lo.y, lo.y, hi.y, hi.y);
  float4 v = lerp(hash(square + lo.z), hash(square + hi.z), f.z);
  v.xy = lerp(v.xy, v.zw, f.y);
  return lerp(v.x, v.y, f.x);
}

// Wind is not the same everywhere: smoother and rougher water by the
// kilometre, which is all there is to see of the waves from a height. This
// never repeats.
float wide_gusts (float3 at) { return 0.5 + 0.60 * (wide(at, 5000) - 0.5) + 0.35 * (wide(at, 1300) - 0.5); }

// ---- Light

// The share of the light on its way that the haze takes: the ground's rule
// (NovaTerrain.cginc), from the eye to a place on the level.
float haze (float from, float away) {
  float h = max(_HazeScaleHeight, 1), a = exp(-max(from, 0) / h), climb = -from / h;
  float mean = abs(climb) < 0.01 ? 0.5 * (a + 1) : (a - 1) / climb;
  return 1 - exp(-_HazeDensity * max(mean, 0) * away);
}

// The sky a mirror to `way` shows, as light and not as seen. KSP's sky over
// Kerbin was measured with the Sun 4 degrees down, 6, 25 and 75 up, at the
// horizon and high; it is dark 15 degrees down. It has no red in it.
float3 at_hour (float set, float3 dusk, float3 low, float3 half_up, float3 noon) {
  float3 c = dusk * saturate((set + 0.26) / 0.19);
  c = lerp(c, low, saturate((set + 0.07) / 0.17));
  c = lerp(c, half_up, saturate((set - 0.10) / 0.32));
  return lerp(c, noon, saturate((set - 0.42) / 0.55)) / 255;
}
float3 toward_sun () { return normalize(mul((float3x3)unity_WorldToObject, _Sun.w > 0 ? _Sun.xyz : _WorldSpaceLightPos0.xyz)); }

v2f vert (appdata v) {
  v2f o;
  float3 ground = v.vertex.xyz + v.morph * _Morph, up = up_at(ground);
  float bed = altitude(ground);
  float3 at = ground - up * bed;
  float3 eye = mul(unity_WorldToObject, float4(_WorldSpaceCameraPos, 1)).xyz;
  float away = distance(eye, at);
  float3 share = shares(-bed);
  Lays lays = lays_of(planes_of(up), true);
  float h = share.x * height_of(_Swell, _Lay[0], _Swell_TexelSize, at, lays, away)
    + share.y * height_of(_Chop, _Lay[1], _Chop_TexelSize, at, lays, away);
  bool skirt = v.id >= 33u * 33u;
  o.bed = float4(bed, 0, skirt, 0);
  // The ground's skirts, which come after its own vertices, are the sea's:
  // they close the hair between patches. Where the bed is seen through the
  // water a skirt would show, and is less than a pixel deep.
  if (skirt) h -= _Skirts > 0.5 ? 0.05 + 0.006 * away : 0.005 + 0.0002 * away;
  o.flat = float4(at, h);
  float upright = saturate(dot(normalize(v.normal + v.lean * (2 * _Morph)), up));
  o.bed.y = sqrt(1 - upright * upright) / max(upright, 0.1);
  o.pos = UnityObjectToClipPos(float4(at + up * h, 1));
  o.bed.w = o.pos.w;
  float set = dot(toward_sun(), up);
  o.low = float4(at_hour(set, float3(70, 84, 84), float3(118, 150, 180), float3(140, 180, 208), float3(200, 210, 210)), altitude(eye));
  o.top = float4(at_hour(set, float3(9, 17, 26), float3(11, 23, 50), float3(14, 30, 67), float3(35, 63, 119)), wide_gusts(at));
  return o;
}

// ---- What a pixel sees of the waves: the slope there, and the mean square
// of the slopes too fine for it.

struct Waves { float3 slope; float finer, height; };
struct Place { float3 at, dx, dy, planes, lace; };

void lay_on (sampler2D tile, float2 lay, float2 at, float2 offset, float2 dx, float2 dy, float share, inout float2 slope, inout float2 rest) {
  SAMPLED;
  // A little coarser than the pixel: a wave's glint must not come and go
  // with where in the pixel it is.
  float2 k = lay * (1.4 / PERIOD);
  float4 t = tex2Dgrad(tile, times(lay, at / PERIOD) + frac(times(lay, offset / PERIOD)), times(k, dx), times(k, dy));
  // Back from the tile's turn to the plane's axes.
  slope += times(float2(lay.x, -lay.y) / length(lay), t.yz) * share;
  rest += float2(share * share * max(t.w - dot(t.yz, t.yz), 0), share * t.x);
}
void add (sampler2D tile, float4 lay, float share, Place p, inout Waves w) {
  bool twice = any(lay.zw != 0);
  Lays l = lays_of(p.planes, twice);
  float2 rest = 0;
  float3 o = _TexOffset.xyz;
  [branch] if (l.first.x > 0) {
    lay_on(tile, lay.xy, p.at.yz, o.yz, p.dx.yz, p.dy.yz, share * l.first.x, w.slope.yz, rest);
    [branch] if (l.second.x > 0) lay_on(tile, lay.zw, p.at.yz, o.yz, p.dx.yz, p.dy.yz, share * l.second.x, w.slope.yz, rest);
  }
  [branch] if (l.first.y > 0) {
    float2 s = 0;
    lay_on(tile, lay.xy, p.at.zx, o.zx, p.dx.zx, p.dy.zx, share * l.first.y, s, rest);
    [branch] if (l.second.y > 0) lay_on(tile, lay.zw, p.at.zx, o.zx, p.dx.zx, p.dy.zx, share * l.second.y, s, rest);
    w.slope.zx += s;
  }
  [branch] if (l.first.z > 0) {
    lay_on(tile, lay.xy, p.at.xy, o.xy, p.dx.xy, p.dy.xy, share * l.first.z, w.slope.xy, rest);
    [branch] if (l.second.z > 0) lay_on(tile, lay.zw, p.at.xy, o.xy, p.dx.xy, p.dy.xy, share * l.second.z, w.slope.xy, rest);
  }
  w.finer += rest.x;
  w.height += rest.y;
}

// Foam and noise are read on the heavier plane alone, but for a band, some
// kilometre wide, where the two change places and one becomes the other.
float3 lace_shares (float3 planes) {
  float3 s = saturate(1 + (planes - max(planes.x, max(planes.y, planes.z))) * 50);
  return s / (s.x + s.y + s.z);
}
// The static texture, `lay` a whole complex number: foam, noise.
float2 lace (float2 lay, Place p) {
  float2 sum = 0;
  float3 o = _TexOffset.xyz, share = p.lace;
  [branch] if (share.x > 0) { SAMPLED; sum += share.x * tex2Dgrad(_Lace, times(lay, p.at.yz / PERIOD) + frac(times(lay, o.yz / PERIOD)), times(lay, p.dx.yz / PERIOD), times(lay, p.dy.yz / PERIOD)).xy; }
  [branch] if (share.y > 0) { SAMPLED; sum += share.y * tex2Dgrad(_Lace, times(lay, p.at.zx / PERIOD) + frac(times(lay, o.zx / PERIOD)), times(lay, p.dx.zx / PERIOD), times(lay, p.dy.zx / PERIOD)).xy; }
  [branch] if (share.z > 0) { SAMPLED; sum += share.z * tex2Dgrad(_Lace, times(lay, p.at.xy / PERIOD) + frac(times(lay, o.xy / PERIOD)), times(lay, p.dx.xy / PERIOD), times(lay, p.dy.xy / PERIOD)).xy; }
  return sum;
}

float3 sky (float3 way, float3 up, float3 low, float3 top, float spread) {
  float high = max(dot(way, up), 0);
  high = sqrt(high * high + spread);
  return GammaToLinearSpace(lerp(low, top, 1 - exp2(-5 * high)) * _Sky.rgb);
}

float4 frag (v2f i) : SV_Target {
  // A skirt has the bed of the edge it hangs from, not that of the ground's
  // skirt below it.
  float2 down = float2(ddx(i.bed.z), ddy(i.bed.z));
  i.bed.x -= i.bed.z * dot(float2(ddx(i.bed.x), ddy(i.bed.x)), down) / max(dot(down, down), 1e-12);
  float depth = i.flat.w - i.bed.x;
  float3 up = up_at(i.flat.xyz);
  float3 eye = mul(unity_WorldToObject, float4(_WorldSpaceCameraPos, 1)).xyz;
  float3 to = eye - (i.flat.xyz + up * i.flat.w);
  float away = length(to);
  to /= away;

  Place p;
  p.at = i.flat.xyz;
  // What of the level a pixel covers: so wide across, longer away from the
  // eye. KSP forces every texture to nine samples along a slant; here it is
  // told of a pixel no longer than _Slant of its widths, but broader.
  float wide_m = away * 2 / (abs(UNITY_MATRIX_P._m11) * _ScreenParams.y), long_m = wide_m / max(abs(dot(to, up)), 0.004);
  float3 aside = cross(up, abs(dot(to, up)) < 0.9999 ? to : up.yzx);
  aside /= length(aside);
  p.dx = aside * max(wide_m, long_m / _Slant);
  p.dy = cross(up, aside) * long_m;
  p.planes = planes_of(up);
  p.lace = lace_shares(p.planes);
  // Of the shore's own waves, a turn a wave.
  float shore = depth / clamp(i.bed.y, 0.015, 1.5), turns = shore / 13;
  float across_turn = fwidth(turns);
  // Fading, skirts would show as lines: two of the sea over each other. What
  // they close is a hair wide then, with the globe's sea behind it.
  bool none = depth < 0 || _Opacity < 1 && i.bed.z > 0;
  // Where the camera for what is near draws over this one's picture, the sea
  // is that camera's: drawn by both it would be twice as thick over a bed
  // that only this one sees. Where a pixel has several samples and the join
  // runs through it, the near one draws only those this side of the join, and
  // both draw it: this one by as much as lies beyond where the water is
  // clear, for it would be twice as thick, and all of it where it is not, for
  // the bed would be bare.
  float beyond = 1;
  if (_ProjectionParams.y > 10) {
    float past = i.bed.w - _NearEnds * 0.9998, astride = _Samples > 1 ? fwidth(i.bed.w) : 0;
    none = none || past + 0.5 * astride < 0;
    beyond = saturate(0.5 + past / max(astride, 1e-4));
    if (_Samples <= 1) beyond = 1;
  }
  float soft = max(fwidth(shore), 0.4);
  // Every derivative is behind: nothing more is worked out over land.
  [branch] if (none) { discard; return 0; }

  float3 share = shares(-i.bed.x);
  Waves w = (Waves)0;
  // Each only where a pixel is not much wider than its waves.
  float far = smoothstep(_Reach.x, _Reach.x * 0.7, away), near = smoothstep(_Reach.y, _Reach.y * 0.67, away), close = smoothstep(_Reach.z, _Reach.z * 0.64, away);
  [branch] if (far > 0) add(_Swell, _Lay[0], share.x * far, p, w);
  [branch] if (near > 0) add(_Chop, _Lay[1], share.y * near, p, w);
  [branch] if (close > 0) add(_Ripple, _Lay[2], share.z * close, p, w);
  w.finer += _Rough.x * share.x * share.x * (1 - far * far) + _Rough.y * share.y * share.y * (1 - near * near) + _Rough.z * share.z * share.z * (1 - close * close);
  // Up to here vertices are within 200 m of each other. The rest of the gusts
  // repeats, and is gone before enough of it is in sight to tell.
  float gust = i.top.w;
  [branch] if (away > 8000) gust = wide_gusts(i.flat.xyz);
  float fair = smoothstep(9000, 4000, away), nigh = smoothstep(2500, 1000, away);
  [branch] if (fair > 0) gust += 0.35 * fair * (lace(float2(3, -2), p).y - 0.5);
  // Read once for this and for the shore.
  bool at_foam = away < _Reach.w && shore < 80;
  float broad = 0.5;
  [branch] if (nigh > 0 || at_foam) broad = lace(float2(17, 11), p).y;
  gust += 0.25 * nigh * (broad - 0.5);
  gust = lerp(1, 0.30 + 1.4 * gust, smoothstep(250000, 60000, away));
  w.finer = (w.finer + _Rough.w) * gust * gust;

  float3 lean = w.slope - up * dot(w.slope, up);
  float3 n = normalize(up - lean);
  float3 sun = toward_sun();
  // How much day there is, for what the sky gives.
  float set = dot(sun, up);
  float3 beam = _LightColor0.rgb * smoothstep(-0.06, 0.04, set);
  float day = smoothstep(-0.18, 0.25, set) * dot(_LightColor0.rgb, 0.3333);
  float3 ambient = max(ShadeSH9(float4(UnityObjectToWorldNormal(up), 1)), 0);
  // As the globe is lit, so that the two are one where it takes over.
  float3 light = beam * max(set, 0) + ambient;

  [branch] if (_Inside > 0.5) {
    // From inside the water: bright overhead, where the sky comes through,
    // and the water's own colour all round.
    float steep = saturate(dot(-to, n));
    float window = smoothstep(0.62, 0.80, steep);
    // Far off, the colour the ground's haze has down here.
    float3 all_round = _Below * (_LightColor0.rgb * saturate(set * 2 + 0.2));
    float3 c = lerp(all_round, float3(0.56, 0.72, 0.84) * _Sky * day, saturate(window * 0.7 + 0.25 * saturate(dot(lean, sun) * 6) + 0.12 * steep));
    float k = 1 - exp(-away / 45);
    return float4(lerp(c, all_round, k), 1);
  }

  // ---- The mirror
  float finer = max(w.finer, 1e-5), rough = sqrt(finer);
  float facing = dot(n, to);
  // Waves that lean away are not seen: the next one is.
  n = facing < 0.02 ? normalize(n + to * (0.02 - facing)) : n;
  facing = max(dot(n, to), 0.02);
  // Of a rough sea (Bruneton, Neyret and Holzschuch 2010).
  float mirror = 0.02 + 0.98 * pow(1 - facing, 5 * exp(-2.69 * rough)) / (1 + 22.7 * pow(rough, 1.5));
  float3 shown = sky(reflect(-to, n), up, i.low.rgb, i.top.rgb, finer) * mirror;
  // The Sun, spread by the waves the pixel does not show.
  float3 half_way = normalize(to + sun);
  float c2 = max(dot(n, half_way), 1e-3); c2 *= c2;
  float glint = exp((1 - 1 / c2) / (2 * finer)) / (2 * UNITY_PI * finer * c2 * c2);
  float half_mirror = 0.02 + 0.98 * pow(1 - saturate(dot(to, half_way)), 5);
  // It is far brighter than a screen: rolled off, so that its middle keeps
  // some of the waves.
  glint *= half_mirror / (4 * max(facing, 0.12));
  shown += beam * (1.15 * glint / (glint + 1.3)) * smoothstep(-0.02, 0.10, set);

  // ---- The water, and the bed through it
  float path = depth * (1 + 0.6 * (1 - dot(to, up)));
  float through = exp(-path / 4);
  float3 water = lerp(_Deep, _Shallow, exp(-depth / 120));
  water = lerp(water, _Clear, exp(-depth / 9) * smoothstep(40000, 8000, away));
  // Waves let the light through where they stand up toward the eye.
  water += _Clear * (0.35 * saturate(w.height * 0.7) * saturate(1 - facing) * share.x);
  water *= light;

  // ---- Foam
  float2 fine = 0.5;
  float foamy = smoothstep(_Reach.w, _Reach.w * 0.13, away);
  float at_shore = exp(-shore / 16) * saturate(1.6 - i.bed.y * 0.5);
  [branch] if (foamy > 0 && (at_shore > 0.01 || away < 3000)) {
    fine = lace(float2(-527, -336), p);
    [branch] if (away < 1200) fine.x = lerp(fine.x, max(fine.x, lace(float2(237, 3116), p).x), 0.6);
  }
  float foam = 0, wet = 1;
  [branch] if (at_foam) {
    // No two stretches of a shore are alike: slow noise, over some 100 m and
    // some 10 m.
    float bits = lace(float2(83, -60), p).y;
    // Waves come in: a steep front, and foam left behind it that thins out;
    // here more, there hardly any.
    float turn = frac(turns + _Surf + 1.3 * broad + 0.5 * bits + 0.3 * fine.y);
    float front_line = smoothstep(0.0, 0.07, turn) * exp(-turn * 3.2);
    front_line = lerp(front_line, 0.29, saturate(across_turn * 2 - 0.3));
    foam = at_shore * front_line * lerp(0.5, 2.1, smoothstep(0.35, 0.7, 0.6 * bits + 0.4 * broad));
    // The last of each runs up the sand and back, so many metres short of
    // where the level would end, and leaves the sand wet.
    float run = 0.5 - 0.5 * cos(UNITY_PI * 2 * (_Surf + 1.3 * broad + 0.4 * bits));
    float back = shore - (7 * run * (0.3 + broad) + 9 * bits - 2.5);
    wet = saturate(back / soft + 0.5);
    // Its rim: broad as it comes, thin and torn as it goes.
    float rim = 0.6 + 5 * (1 - run) * bits;
    foam = max(foam, smoothstep(rim + soft, 0, abs(back)) * lerp(0.35, 1.0, smoothstep(0.3, 0.65, bits)) * saturate(rim / soft));
  }
  foam *= lerp(1, 0.75, smoothstep(80, 500, away));
  // And here and there a crest, out at sea, while it is more than a speck.
  float crest = smoothstep(0.70, 1.25, w.height * gust) * share.x * smoothstep(1500, 500, away);
  foam = max(foam, crest * 0.45);
  // A little of it is lace, all of it solid.
  foam = saturate(foam * 1.7 - (1 - fine.x) * 0.8) * foamy;
  // Nothing at all of water: no hard edge.
  float edge = saturate(depth / 0.05) * wet;

  // ---- Together. Light adds up as light; the screen holds colours as seen,
  // and what comes through is there already: it is taken for sand.
  float kept = through * (1 - mirror);
  float3 sand = float3(0.50, 0.46, 0.38) * light;
  float3 c = LinearToGammaSpace(shown + GammaToLinearSpace(water) * (1 - through) * (1 - mirror) + GammaToLinearSpace(sand) * kept);
  // Fading, it is drawn before the ground and hides its bed: it keeps that
  // sand of its own, or the bed would show through it over the globe.
  if (_Opacity >= 1) c = max(c - sand * kept, 0);
  float solid = _Opacity < 1 ? 1 : 1 - kept;
  c = lerp(c, 0.92 * light, foam);
  solid = lerp(solid, 1, foam);
  c *= edge;
  // Sand it has just left is darker; no line from farther off.
  solid = lerp(0.22 * smoothstep(0, 5, shore) * smoothstep(2000, 400, away), solid, edge);

  [branch] if (_HazeDensity > 0) {
    float3 glow = _HazeColour.rgb * (_LightColor0.rgb * saturate(set * 2 + 0.2));
    c = lerp(c, glow * solid, haze(i.low.w, away));
  }
#ifdef NOVA_COUNT
  Lays shown_lays = lays_of(p.planes, true);
  return float4(_Show > 3.5 ? p.lace : _Show > 2.5 ? shown_lays.second : _Show > 1.5 ? shown_lays.first : _Show > 0.5 ? p.planes : float3(samples / 32, 0, 0), 1);
#endif
  return float4(c, solid) * (_Opacity * lerp(beyond, 1, solid));
}
#endif
