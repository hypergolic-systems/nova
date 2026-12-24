// Hot rock in a cave, added over the cave as Nova/Terrain draws it: thin
// cracks that glow, and what of their light falls on the rock around.
//
// MESH: the cave's own (Terrain.shader), and
//   TEXCOORD3   x: how hot the rock is, 0 to 1: how wide its cracks are open.
//               y: how much light of hot rock falls there, 0 to 1.
// _TexOffset as Terrain.shader's; _Noise is its texture of random numbers.
Shader "Nova/CaveGlow" {
  Properties {
    _Noise ("Random numbers", 3D) = "" {}
    _TexOffset ("Centre from the planet's, wrapped", Vector) = (0,0,0,0)
    _Hot ("The light of a crack's middle", Color) = (1.0, 0.50, 0.14, 1)
    _Warm ("And of its sides", Color) = (0.72, 0.11, 0.015, 1)
    _Fall ("Rock lit by them", Color) = (0.20, 0.060, 0.022, 1)
  }
  SubShader {
    Tags { "Queue"="Geometry+1" "RenderType"="Opaque" "IgnoreProjector"="True" }
    Pass {
      Blend One One
      ZWrite Off
      Offset -0.05, -2
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #include "UnityCG.cginc"
      sampler3D _Noise;
      float4 _TexOffset;
      float3 _Hot, _Warm, _Fall;
      struct appdata { float4 vertex : POSITION; float4 glow : TEXCOORD3; };
      struct v2f { float4 pos : SV_POSITION; float3 at : TEXCOORD0; float2 glow : TEXCOORD1; };
      v2f vert (appdata v) {
        v2f o;
        o.pos = UnityObjectToClipPos(v.vertex);
        o.at = v.vertex.xyz + _TexOffset.xyz;
        o.glow = v.glow.xy;
        return o;
      }
      // Smooth random numbers, `size` metres from one to the next; 50 to the
      // texture, so 50 sizes must go into 12500 m a whole number of times.
      float field (float3 at, float size) {
        float3 p = at / size, whole = floor(p), f = p - whole;
        f = f * f * (3 - 2 * f);
        return tex3Dlod(_Noise, float4((whole + f + 0.5) / 50, 0)).r;
      }
      float4 frag (v2f i) : SV_Target {
        float heat = saturate(i.glow.x), light = saturate(i.glow.y);
        // A crack is where a field passes through its middle value: a line
        // that never ends in the open. Wandering, and of uneven width.
        float3 at = i.at + 1.1 * (float3(field(i.at, 1.25), field(i.at.yzx + 17, 1.25), field(i.at.zxy + 31, 1.25)) - 0.5);
        float off = abs(field(at, 5) - 0.5), fine = abs(field(at + 9, 2.5) - 0.5);
        float uneven = 0.55 + 0.9 * field(i.at + 5, 2.5);
        // How far a pixel reaches: a crack thinner than one is fainter instead.
        float pixel = max(fwidth(off), 1e-5), finer = max(fwidth(fine), 1e-5);
        float wide = 0.055 * heat * uneven, narrow = 0.035 * saturate(heat * 1.6 - 0.6) * uneven;
        float middle = saturate((0.45 * wide - off) / pixel + 0.5) * saturate(wide / pixel);
        float side = saturate(1 - off / max(2.2 * wide, pixel)) * saturate(2.2 * wide / pixel);
        float small = saturate(1 - fine / max(2 * narrow, finer)) * saturate(2 * narrow / finer);
        float3 c = _Hot * (middle * smoothstep(0.15, 0.7, heat)) + _Warm * (side * side + 0.6 * small * small) * smoothstep(0.02, 0.4, heat);
        return float4(c + _Fall * light, 0);
      }
      ENDCG
    }
  }
}
