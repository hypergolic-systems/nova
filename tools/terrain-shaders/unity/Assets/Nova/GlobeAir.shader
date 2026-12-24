// The air between the eye and a planet's globe in scaled space: the same as
// before the ground that goes over into it (Air.cginc), which stock's globe
// has only a rim of. Laid over the globe, on its own mesh.
//
// For each pixel, not each vertex: the globe's are a degree apart.
Shader "Nova/GlobeAir" {
  Properties {
    _AirShape ("The air's shape (Air.cginc)", Vector) = (0,0,0,0)
    _AirScatter ("Light scattered", Vector) = (0,0,0,0)
    _AirLoss ("Light lost", Vector) = (0,0,0,0)
    _AirSun ("Toward the Sun, in the world's axes", Vector) = (0,1,0,0)
    _AirScale ("Metres to a unit of the world", Float) = 6000
    _AirMuch ("How much of it is drawn, 0 to 1", Float) = 1
  }
  CGINCLUDE
  #pragma target 3.5
  #pragma vertex vert
  #include "UnityCG.cginc"
  #include "Air.cginc"
  float4 _AirSun;
  float _AirScale, _AirMuch;
  struct v2f { float4 pos : SV_POSITION; float3 at : TEXCOORD0; };
  v2f vert (float4 v : POSITION) {
    v2f o;
    o.pos = UnityObjectToClipPos(v);
    o.at = mul((float3x3)unity_ObjectToWorld, v.xyz) * _AirScale;
    return o;
  }
  float4 air_before (v2f i) {
    float3 eye = (_WorldSpaceCameraPos - unity_ObjectToWorld._m03_m13_m23) * _AirScale;
    return air_between(eye, i.at, _AirSun.xyz);
  }
  ENDCG
  SubShader {
    Tags { "Queue"="Geometry+1" "RenderType"="Transparent" "IgnoreProjector"="True" }
    ZWrite Off
    // Not by the slope: at the globe's edge a facet hidden behind it would show.
    Offset 0, -1
    // through_air in two: what is left of the globe's light, then the air's.
    Pass {
      Blend Zero SrcColor
      CGPROGRAM
      #pragma fragment frag
      float4 frag (v2f i) : SV_Target {
        return float4(lerp(1, through_air(1, air_before(i), 0), _AirMuch), 1);
      }
      ENDCG
    }
    Pass {
      Blend One One
      CGPROGRAM
      #pragma fragment frag
      float4 frag (v2f i) : SV_Target { return float4(air_before(i).rgb * _AirMuch, 0); }
      ENDCG
    }
  }
}
