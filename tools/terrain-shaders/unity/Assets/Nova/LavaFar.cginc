// Nova/LavaRibbon. The interface is in LavaRibbon.shader.
#ifndef NOVA_LAVA_FAR
#define NOVA_LAVA_FAR
#include "LavaLook.cginc"

float4 _Up;
float _Alone, _LakeM, _Left;
sampler2D _Cut;
// LavaRibbon.CutOver, CutSide.
#define CUT_OVER 1.1
#define CUT_SIDE 65.0
// Half the least width; the least the halo reaches, pixels.
#define LEAST 1.0
#define HALO 7.0
// The side of its way a stream's right is on, seen from above.
#define HAND -1

struct appdata {
  float4 vertex : POSITION;
  float3 right : NORMAL;
  float4 side : TEXCOORD0;
  float4 flow : TEXCOORD1;
  float3 way : TEXCOORD2;
};
struct v2f {
  float4 pos : SV_POSITION;
  // Across and past the end from the middle, half the width drawn, half the
  // real width, m.
  float4 across : TEXCOORD0;
  // Down the flow, m/s, how much of it is seen, in the lake.
  float4 flow : TEXCOORD1;
  // The place; how far in front.
  float4 at : TEXCOORD2;
  // Crust; how far the halo reaches, m.
  float2 more : TEXCOORD3;
  // East and north, m/s.
  float2 pace : TEXCOORD4;
};

float2 on_screen (float4 c) { return c.xy / c.w * _ScreenParams.xy * 0.5; }

v2f vert (appdata v) {
  v2f o;
  float3 p = v.vertex.xyz, eye = mul(unity_WorldToObject, float4(_WorldSpaceCameraPos, 1)).xyz;
  float away = distance(eye, p), side = v.side.x, half_m = v.side.z;
  float4 c = UnityObjectToClipPos(float4(p, 1));
  float4 a = UnityObjectToClipPos(float4(p + v.right * max(half_m, 1), 1)), b = UnityObjectToClipPos(float4(p + v.way * max(half_m, 1), 1));
  // How far in front, in metres whatever the object's scale.
  float scale = length(unity_ObjectToWorld._m00_m10_m20);
  bool beside = min(c.w, min(a.w, b.w)) < 0.2 * away * scale;
  // How wide it is on the screen, straight across it. Never as thin as its
  // edge: some of what is rough on it is always seen. Its right side is on
  // one side of its way on the screen for every node, also where the slope
  // turns from the eye: a line that changed sides would have a gap there.
  float hand = sign(UNITY_MATRIX_P._m11 * determinant((float3x3)unity_ObjectToWorld)) * HAND;
  float2 s = 0, n = float2(1, 0);
  float pixels = 1;
  if (!beside) {
    float2 t = on_screen(b) - on_screen(c);
    n = hand * normalize(float2(-t.y, t.x) + 1e-6);
    s = on_screen(a) - on_screen(c);
    pixels = v.flow.w > 0.5 ? min(length(s), length(t)) : max(abs(dot(s, n)), 0.08 * max(length(s), length(t)));
    pixels = max(pixels * (half_m / max(half_m, 1)), 1e-3);
  }
  float drawn = max(pixels, LEAST), halo = max(1.1 * drawn, HALO);
  // Of the lake the metres a pixel has; of a stream thinner than it is drawn
  // those it would have at that width, or two nodes' would not go together.
  float metre = max(half_m, 0.01) / (v.flow.w > 0.5 ? pixels : max(pixels, LEAST));
  float reach = drawn + halo;
  if (beside) { drawn = halo = 1; metre = half_m; reach = 2; }
  o.across = float4(side * reach * metre, v.side.y * reach * metre, drawn * metre, pixels * metre);
  o.pos = c;
  [flatten] if (beside || v.flow.w > 0.5) {
    p += v.right * o.across.x + v.way * o.across.y;
    o.pos = UnityObjectToClipPos(float4(p, 1));
  } else {
    // Straight across on the screen; but where it is so wide that the halo is
    // no wider for being seen, its sides are where the lava's are: a bend seen
    // from low down has them far along it.
    float2 lean = (s - n * dot(s, n)) / pixels * smoothstep(0.5, 1, 1.1 * pixels / HALO);
    o.pos.xy += (n + lean) * (side * reach) * 2 / _ScreenParams.xy * c.w;
    p += v.right * (side * reach * metre);
  }
  float in_front = o.pos.w;
  // Lava lies in a hollow or a bed, which coarse ground fills: farther off it
  // is brought nearer (nova-terrain's tests hold the ground to it).
  float nearer = lerp(0.006, 0.015, smoothstep(2500, 6000, away));
  float4 near = UnityObjectToClipPos(float4(lerp(p, eye, nearer), 1));
  if (near.w > 0) o.pos.z = near.z / near.w * o.pos.w;
  // Nearer than any of it is seen there is none: a triangle lies wholly
  // nearer, or is clipped by the pixel.
  if (_Alone < 0.5 && away + 1.5 * reach * metre + 80 < NEAR_FROM) o.pos = float4(0, 0, -2, 1);
  // Behind the planet.
  float3 centre = _Up.xyz * _Up.w;
  float r = _PlanetRadius, he = max(length(centre + eye) - r, 0), hp = max(v.flow.z, 0) + 60;
  float seen_to = sqrt(he * (2 * r + he)) + sqrt(hp * (2 * r + hp));
  float shown = smoothstep(seen_to, 0.985 * seen_to, away);
  o.flow = float4(v.flow.xy, shown, v.flow.w);
  o.at = float4(p, in_front);
  float2 level = float2(dot(v.way, _East), dot(v.way, _North));
  o.pace = v.flow.y * level / max(length(level), 0.1);
  // It goes black at the sea.
  o.more = float2(lerp(v.side.w, 1.25, smoothstep(9, 1, v.flow.z)), halo * metre);
  return o;
}

float4 frag (v2f i) : SV_Target {
  once(i.at.w);
  float3 at = i.at.xyz, up = normalize(_Up.xyz * _Up.w + at), eye = mul(unity_WorldToObject, float4(_WorldSpaceCameraPos, 1)).xyz;
  float lake = i.flow.w, away = distance(eye, at), part = max(smoothstep(NEAR_FROM, NEAR_MID, away), _Alone) * i.flow.z;
  clip(min(part - 1e-3, lake > 0.5 ? 1 : length(at) - _LakeM));
  float3 to = (eye - at) / away, sun = to_sun(up);
  float night = night_of(up, sun);
  float d = length(i.across.xy) - i.across.z, around = d, share = saturate(i.across.w / i.across.z);
  float2 q = float2(dot(at, _East), dot(at, _North)), qx, qy;
  // What the edits took of the lake: a shore like its own, and from where a
  // pixel is as wide as the lake, dimmer by as much.
  float wide = length(fwidth(q)) * share, left = 1, lit = 1;
  [branch] if (lake > 0.5 && _Left < 1) {
    SAMPLED;
    float off = tex2Dlod(_Cut, float4((q * share / (CUT_OVER * _LakeM) * (CUT_SIDE - 1) / CUT_SIDE + 1) * 0.5, 0, 0)).r;
    float point_like = smoothstep(0.15, 0.6, wide / _LakeM);
    d = lerp(max(d, -off / share), d, point_like);
    left = lerp(1, _Left, point_like);
    // Into it the light falls no farther than the patches' does.
    float h = max(-off, 0) / max(44, HALO * wide);
    lit = lerp(exp(-3.2 * h) * smoothstep(1, 0.5, h), 1, point_like);
  }
  float cover = saturate(0.5 - d / max(fwidth(d), 1e-3));
#ifdef NOVA_HIDE
  // While the patches are whole they hide it themselves, and they are hidden
  // too: not before the line is all but whole. A stream thinner than it is
  // drawn hides nothing: it lies over itself in every bend.
  float whole = max(smoothstep(NEAR_MID - 100, NEAR_MID, away), _Alone) * i.flow.z;
  return float4(0, 0, 0, cover * (lake > 0.5 ? share * left : smoothstep(0.7, 1, share)) * whole);
#endif
  // A dim line is still a line to an eye used to the dark.
  float gain = share * lerp(1, 1 + 8 * (1 - share), night) * left;
  // The patches' (LavaOnGround.cginc).
  float pixel = pixel_on(to, up, away, qx, qy), coarse = lake > 0.5 ? 4.5 : 1, blur = saturate(pixel / (3 * coarse) - 0.3);
  // A pixel so long that there is a mean of plates in it, on what is far: from
  // low down pixels are as long on the patches, which have plates there.
  float far = lake > 0.5 ? 36 : 22, plain = saturate((pixel - 1) / (far - 1)) * smoothstep(NEAR_MID, 2 * NEAR_MID, away);
  float bare = lake > 0.5 ? LAKE_BARE : bare_of(i.more.x);
  float3 c = 0, mean = bare_glow(bare, night), ambient = max(ShadeSH9(float4(UnityObjectToWorldNormal(up), 1)), 0);
  float3 rock = 0.18 * (1 - bare) * (saturate(dot(up, sun)) * _LightColor0.rgb + ambient);
  [branch] if (cover > 0) {
    [branch] if (plain < 1) {
      float bank = 1 - smoothstep(0, 5, -d);
      Skin s;
      if (lake > 0.5) s = standing(q, qx, qy, -d, i.more.x, blur);
      else s = flowing(q, qx, qy, i.pace, saturate(cover_of(i.more.x) + 0.3 * bank), blur);
      c = seen(s, up, up, sun, to, night, ambient);
    }
    c = lerp(c, mean + rock, plain);
  }
  float solid = cover * share * left;
  c *= cover * gain;
  // The halo: by night, and hardly by day.
  float h = max(around, 0) / i.more.y;
  c += mean * (exp(-3.2 * h) * smoothstep(1, 0.5, h) * (1 - cover) * lit * gain * lerp(0.03, 0.42, night));
  [branch] if (_HazeDensity > 0) {
    float k = haze(length(_Up.xyz * _Up.w + eye) - _PlanetRadius, 300, away);
    c = c * (1 - k) + haze_colour(up, sun) * (k * solid);
  }
#ifdef NOVA_COUNT
  return float4(samples / 32, 0, 0, 1);
#endif
  return float4(c, solid) * part;
}
#endif
