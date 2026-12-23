// Stock's sky, for pictures without KSP: its formula is Air.cginc's, to the
// top of the air.
Shader "Hidden/Nova/Sky" {
  SubShader {
    Tags { "Queue"="Background" }
    Pass {
      Cull Off ZWrite Off ZTest Always
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #include "UnityCG.cginc"
      #define NOVA_AIR_SKY
      #include "../Nova/Air.cginc"
      // Of the eye; and toward the Sun.
      float4 _Up, _Sun;
      struct v2f { float4 pos : SV_POSITION; float3 way : TEXCOORD0; };
      v2f vert (float4 v : POSITION) {
        v2f o;
        o.pos = UnityObjectToClipPos(v);
        o.way = mul(unity_ObjectToWorld, v).xyz - _WorldSpaceCameraPos;
        return o;
      }
      float4 frag (v2f i) : SV_Target {
        float3 eye = _Up.xyz * _Up.w;
        return float4(air_between(eye, eye + normalize(i.way) * 1e7, _Sun.xyz).rgb, 1);
      }
      ENDCG
    }
  }
}
