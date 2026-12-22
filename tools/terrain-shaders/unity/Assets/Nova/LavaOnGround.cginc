// Nova/Lava. The interface is in Lava.shader.
#ifndef NOVA_LAVA_ON_GROUND
#define NOVA_LAVA_ON_GROUND
#include "LavaLook.cginc"

float4 _Up, _FromLake;
float _Morph, _Above, _LakeM, _Part;

// How far from the lava its light on the ground is drawn, m (LavaMeshes.LitM).
#define LIT_M 44.0

struct appdata {
  float4 vertex : POSITION;
  float3 normal : NORMAL;
  float3 morph : TEXCOORD0;
  float4 flow : TEXCOORD1;
  float4 edge : TEXCOORD2;
  float4 way : TEXCOORD3;
};
struct v2f {
  float4 pos : SV_POSITION;
  // xyz: the place about the patch's centre; w: how far in front.
  float4 at : TEXCOORD0;
  float3 normal : TEXCOORD1;
  float4 flow : TEXCOORD2;
  // edge_m, share, above the sea's level.
  float3 edge : TEXCOORD3;
  float4 way : TEXCOORD4;
};

v2f vert (appdata v) {
  v2f o;
  v.vertex.xyz += v.morph * _Morph;
  o.pos = UnityObjectToClipPos(v.vertex);
  float3 at = v.vertex.xyz;
  o.at = float4(at, o.pos.w);
  o.normal = v.normal;
  o.flow = v.flow;
  float w = _Up.w, more = 2 * w * dot(at, _Up.xyz) + dot(at, at);
  o.edge = float3(lerp(v.edge.xy, v.edge.zw, _Morph), _Above + more / (w + sqrt(max(w * w + more, 0))));
  o.way = v.way;
  return o;
}

float4 frag (v2f i) : SV_Target {
  once(i.at.w);
  float3 at = i.at.xyz, up = normalize(_Up.xyz * _Up.w + at), eye = mul(unity_WorldToObject, float4(_WorldSpaceCameraPos, 1)).xyz;
  float away = distance(eye, at), near = smoothstep(NEAR_TO, NEAR_MID, away);
  float3 to = (eye - at) / away, sun = to_sun(up);
  float night = night_of(up, sun), edge = i.edge.x;
  // A skirt fills the step where the ground's patches do not quite meet. What
  // is seen on it is what the surface would be, were it there: where the way
  // to the eye comes up through that.
  float3 on = at + to * (i.way.w / max(dot(to, up), 0.05));
  float2 lake = _FromLake.xy + float2(dot(on, _East), dot(on, _North));
  float3 n = normalize(i.normal);
  float2 lx, ly;
  // The lake's own rim is not quite round; a flow is counted from its middle.
  float in_lake = max(smoothstep(1.06, 0.94, length(lake) / _LakeM), step(i.flow.x, _LakeM + 0.5));
  float pixel = pixel_on(to, n, away, lx, ly), blur = saturate(pixel / 3 - 0.3);
  float slope = fwidth(edge);
  // It goes black where the sea takes it.
  float sea = smoothstep(7, 0.5, i.edge.z);
  float crust = lerp(i.flow.w, 1.25, sea);
  float3 way = normalize(i.way.xyz + up * 1e-4), right = cross(up, way);

  float inside = saturate(edge / max(slope, 1e-3) + 0.5);
  clip(max(inside, edge + LIT_M) * near - 1e-3);
  // By distance: compiled, `near >= 1` came out true where it is not, and the
  // ground was a hole there.
  bool whole = inside >= 1 && away <= NEAR_MID;
  if (_Part > 0.5 && (_Part > 2.5 || whole != (_Part < 1.5))) discard;

  float3 c = 0;
  [branch] if (inside > 0) {
    // Torn, not smooth: thick crust grows in from the banks.
    float bank = 1 - smoothstep(0, 5, edge);
    crust = saturate(cover_of(crust) + 0.3 * bank);
    Skin s = (Skin)0;
    [branch] if (in_lake < 1) s = flowing(lake, lx, ly, i.flow.z * float2(dot(i.way.xyz, _East), dot(i.way.xyz, _North)), crust, blur);
    [branch] if (in_lake > 0) {
      Skin l = standing(lake, lx, ly, edge, i.flow.w, saturate(pixel / 14 - 0.3));
      s.heat = lerp(s.heat, l.heat, in_lake); s.slope = lerp(s.slope, l.slope, in_lake); s.grain = lerp(s.grain, l.grain, in_lake); s.height = lerp(s.height, l.height, in_lake);
    }
    s.heat *= 1 - 0.9 * sea;
    float bumps = saturate(1.4 - away / 500);
    float3 m = normalize(n - (_East * s.slope.x + _North * s.slope.y) * (2.2 * bumps));
    float3 ambient = max(ShadeSH9(float4(UnityObjectToWorldNormal(m), 1)), 0);
    c = seen(s, m, up, sun, to, night, ambient) * lerp(1, i.edge.y, night * (1 - in_lake));
  }
  // The ground beside it, as far as the figures go: from the side the lava is
  // on, over rock that is all but black.
  [branch] if (inside < 1) {
    float out_m = max(-edge, 0);
    float3 toward = normalize(-sign(i.flow.y) * right + up * 0.35);
    float facing = 0.25 + 0.75 * saturate(dot(n, toward) * 0.9 + 0.1);
    float much = (1 - smoothstep(14, LIT_M, out_m)) / (1 + out_m / 14) * facing * i.edge.y * (1 - sea);
    SAMPLED;
    float rough = tex2Dgrad(_Relief, lake / 17, lx / 17, ly / 17).b;
    float3 lit = far_glow(saturate(i.flow.w * 0.8), night) * float3(1, 0.62, 0.5) * (much * (0.35 + 0.9 * rough) * lerp(0.22, 1.7, night));
    c = lerp(lit, c, inside);
  }
  float solid = inside;
  [branch] if (_HazeDensity > 0) {
    float high = length(_Up.xyz * _Up.w + eye) - _PlanetRadius;
    float k = haze(high, i.edge.z, away);
    c = c * (1 - k) + haze_colour(up, sun) * (k * solid);
  }
#ifdef NOVA_COUNT
  return float4(samples / 32, 0, 0, 1);
#endif
  return float4(c, solid) * near;
}
#endif
