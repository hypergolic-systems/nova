// The Sun's shadow on what stands on Nova's ground: put in the place of
// Unity's Internal-ScreenSpaceShadows (GraphicsSettings, CraftShadow.cs) while
// craft have shadow maps of their own. It is Unity's for every light and
// camera but one:
//   _NovaScreen  vector (global): xyz the way to the Sun, unit; w 1: this
//                camera's shadow of the light that stands there is taken from
//                the craft's maps (CraftShadow.cginc). Unity's own map of it
//                is then not looked at. 2: from both, the darker.
Shader "Nova/ScreenShadow" {
  Properties { _ShadowMapTexture ("", any) = "" {} }
  CGINCLUDE
  #include "UnityCG.cginc"
  UNITY_DECLARE_SHADOWMAP(_ShadowMapTexture);
  float4 _ShadowMapTexture_TexelSize;
  #define SHADOWMAPSAMPLER_DEFINED
  #define SHADOWMAPSAMPLER_AND_TEXELSIZE_DEFINED
  #include "UnityShadowLibrary.cginc"
  #include "CraftShadow.cginc"
  sampler2D_float _CameraDepthTexture;
  float4 _NovaScreen;
  struct appdata { float4 vertex : POSITION; float2 uv : TEXCOORD0; float3 ray : TEXCOORD1; };
  struct v2f { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float3 ray : TEXCOORD1; };
  v2f vert (appdata v) { v2f o; o.pos = UnityObjectToClipPos(v.vertex); o.uv = v.uv; o.ray = v.ray; return o; }

  // Which of Unity's four maps a place is in.
  float4 weights (float3 at, float z) {
#if defined(SHADOWS_SPLIT_SPHERES)
    float3 a = at - unity_ShadowSplitSpheres[0].xyz, b = at - unity_ShadowSplitSpheres[1].xyz, c = at - unity_ShadowSplitSpheres[2].xyz, d = at - unity_ShadowSplitSpheres[3].xyz;
    float4 w = float4(dot(a,a), dot(b,b), dot(c,c), dot(d,d)) < unity_ShadowSplitSqRadii;
    w.yzw = saturate(w.yzw - w.xyz);
    return w;
#else
    return float4(z >= _LightSplitsNear) * float4(z < _LightSplitsFar);
#endif
  }
  float unitys (float3 at, float z, bool soft) {
#if defined(SHADOWS_SINGLE_CASCADE)
    float3 c = mul(unity_WorldToShadow[0], float4(at, 1)).xyz;
#else
    float4 w = weights(at, z);
    float3 c = 0;
    for (int k = 0; k < 4; k++) c += mul(unity_WorldToShadow[k], float4(at, 1)).xyz * w[k];
#if defined(UNITY_REVERSED_Z)
    c.z += 1 - dot(w, 1);
#endif
#endif
    if (!soft) return UNITY_SAMPLE_SHADOW(_ShadowMapTexture, c);
    // As Unity's own does: to the bit.
    return UnitySampleShadowmap_PCF7x7(float4(c, 1), 0);
  }

  float4 collect (v2f i, bool soft) {
    float part = Linear01Depth(SAMPLE_DEPTH_TEXTURE(_CameraDepthTexture, i.uv));
    // Nothing was drawn here.
    [branch] if (part >= 1) return 1;
    // Of a camera with perspective, as all of KSP's flight are.
    float3 view = i.ray * part;
    float3 at = mul(unity_CameraToWorld, float4(view, 1)).xyz;
    // The third row of Unity's own matrix is along the light it is of.
    float lit = 1;
    [branch] if (_NovaScreen.w > 0.5 && abs(dot(normalize(unity_WorldToShadow[0][2].xyz), _NovaScreen.xyz)) > 0.99999) {
      // A little up the ray: a camera's depth is only so exact.
      lit = craft_shadow(at + _NovaScreen.xyz * (0.01 + 4e-7 * view.z * view.z));
      if (_NovaScreen.w < 1.5) return lit;
    }
    return min(lit, lerp(_LightShadowData.r, 1, unitys(at, view.z, soft)));
  }
  float4 hard (v2f i) : SV_Target { return collect(i, false); }
  float4 soft (v2f i) : SV_Target { return collect(i, true); }
  ENDCG
  SubShader { Tags { "ShadowmapFilter"="HardShadow" } Pass { ZWrite Off ZTest Always Cull Off
    CGPROGRAM
    #pragma target 3.5
    #pragma vertex vert
    #pragma fragment hard
    #pragma multi_compile_shadowcollector
    ENDCG } }
  // Unity asks for this one where a device has it, which all of KSP's have.
  SubShader { Tags { "ShadowmapFilter"="PCF_SOFT" } Pass { ZWrite Off ZTest Always Cull Off
    CGPROGRAM
    #pragma target 3.5
    #pragma vertex vert
    #pragma fragment soft
    #pragma multi_compile_shadowcollector
    ENDCG } }
}
