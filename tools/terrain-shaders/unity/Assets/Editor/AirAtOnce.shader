// A ball of one colour, about _Middle, behind its planet's air, in one go and in metres, as
// ground is drawn: what GlobeAir.shader must come to (AirTests.cs).
Shader "Hidden/Nova/AirAtOnce" {
  SubShader {
    Pass {
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #include "UnityCG.cginc"
      #include "../Nova/Air.cginc"
      float4 _Colour, _Toward;
      float3 _Middle;
      float _Bare, _Metres;
      struct v2f { float4 pos : SV_POSITION; float3 at : TEXCOORD0; };
      v2f vert (float4 v : POSITION) {
        v2f o;
        o.pos = UnityObjectToClipPos(v);
        o.at = (mul(unity_ObjectToWorld, v).xyz - _Middle) * _Metres;
        return o;
      }
      float4 frag (v2f i) : SV_Target {
        if (_Bare > 0) return _Colour;
        return float4(through_air(_Colour.rgb, air_between((_WorldSpaceCameraPos - _Middle) * _Metres, i.at, _Toward.xyz), 1), 1);
      }
      ENDCG
    }
  }
}
