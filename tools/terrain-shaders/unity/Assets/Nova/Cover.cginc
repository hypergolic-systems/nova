// What grows where, finer than the ground's vertices say. A vertex knows the
// shares of grass, wood, dry grass and sand round it, which the recipe makes
// from the land: its height, slope, hollows and which way it faces. Blended,
// shares are a wash. Here each pixel has one or another, in patches some 420,
// 130 and 38 m across, so many of each that their mean is the vertices'
// shares: woods with an edge and clearings in them, thinning out up a slope.
//
// What a pixel is too wide to show stays blended, so nothing changes in the
// mean as the ground goes far off and the globe takes its place.
//
// At most 3 samples of _Noise a pixel, and some 60 instructions.
#ifndef NOVA_COVER_INCLUDED
#define NOVA_COVER_INCLUDED

// How much of it there is, 0 to 1: 0 on a planet nothing grows on.
float _Patches;

// Where stock's own lawns are, from the planet's centre, m, and how far they
// reach; and by how much their grass is brighter than ours, linear.
float4 _LawnAt, _Lawn;
// What to multiply the grass by at a place, for a vertex: stock's lawns end in
// ours with no line between.
float3 lawn (float3 place) {
  return _LawnAt.w > 0 ? lerp(1, _Lawn.rgb, smoothstep(2.6 * _LawnAt.w, _LawnAt.w, distance(place, _LawnAt.xyz))) : 1;
}

#define COVER_NOISE 50.0
// Smooth random numbers in cells `cell` m wide. `centre`: the patch's, from the
// planet's: some centimetres of it are lost, which do not count here.
float cover_noise (float3 at, float3 centre, float cell) {
  float3 q = centre / cell, x = at / cell + (q - COVER_NOISE * floor(q / COVER_NOISE)), i = floor(x), f = x - i;
  TAKES(1)
  return tex3Dlod(_Noise, float4((i + f * f * (3 - 2 * f) + 0.5) / COVER_NOISE, 0)).r;
}

// Whether a pixel is of a kind that has `share` of the ground, the pixel's
// own number `u`, any from 0 to 1 as likely as another.  Between the two is
// a wide belt of some of each, which the shader then draws as clumps.
float cover_has (float share, float u) {
  float t = saturate((share - u) * 1.6 + 0.5);
  return lerp(1, t * saturate(share * 16), saturate((1 - share) * 16));
}

// `w`: the shares of materials 0 to 3, which come out with the same sum.
// `lean`: how the ground leans from level; a patch then keeps to one side of a
// ridge or a gully, not across it. `pixel`: how wide a pixel is there, m.
void cover (inout float4 w, float3 at, float3 centre, float3 lean, float pixel) {
  float all = w.x + w.y + w.z + w.w;
  float3 p = at + lean * 500;
  // From high up, where the clumps in the textures are as wide as a pixel too,
  // patches in full would be camouflage.
  float wide = saturate(420 / (2 * pixel) - 1) * lerp(1, 0.55, saturate(pixel / 10)) * _Patches;
  [branch] if (all < 0.02 || max(w.x, max(w.y, max(w.z, w.w))) > 0.995 * all || wide <= 0) return;
  float middle = saturate(130 / (2 * pixel) - 1), fine = saturate(38 / (2 * pixel) - 1);
  // The edges of the wide patches bend by the next, and theirs by the finest.
  float a, b = 0.5, c = 0.5;
  [branch] if (fine > 0) c = lerp(0.5, cover_noise(p.zxy, centre.zxy, 38), fine);
  p += (c - 0.5) * 60 * float3(-1, 1, 1);
  [branch] if (middle > 0) b = lerp(0.5, cover_noise(p.yzx, centre.yzx, 130), middle);
  a = cover_noise(p + (b - 0.5) * 300 * float3(1, -1, 1), centre, 420);
  // As evenly spread as such sums can be.
  float u = smoothstep(0.30, 0.70, 0.38 * a + 0.32 * b + 0.30 * c);
  float v = smoothstep(0.30, 0.70, 0.42 * b + 0.28 * (1 - a) + 0.30 * c);
  float wood = w.y / all, left = max(all - w.y, 1e-4), dry = w.z / left, sand = w.w / max(left - w.z, 1e-4);
  wood = cover_has(wood, u);
  dry = cover_has(dry, v);
  sand = cover_has(sand, 1 - u);
  float4 one = float4((1 - wood) * (1 - dry) * (1 - sand), wood, (1 - wood) * dry, (1 - wood) * (1 - dry) * sand);
  w = lerp(w, one * all, wide);
}
#endif
