// What a craft's own shadow map is drawn with (CraftShadow.cginc), in place
// of its parts' own shaders, by their RenderType: what is solid, and what has
// holes in its texture. What can be seen through casts nothing.
Shader "Nova/CraftShadow" {
  Properties { _MainTex ("", 2D) = "white" {} _Cutoff ("", Float) = 0.5 _Color ("", Color) = (1,1,1,1) }
  CGINCLUDE
  #include "UnityCG.cginc"
  // Drawn a little farther down the ray than it is: an edge is five texels
  // wide, and a part must not lie in the shadow of its own next texel.
  ENDCG
  SubShader {
    Tags { "RenderType"="Opaque" }
    Pass {
      ColorMask 0 Cull Off Offset 3, 3
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      float4 vert (float4 v : POSITION) : SV_POSITION { return UnityObjectToClipPos(v); }
      float4 frag () : SV_Target { return 0; }
      ENDCG
    }
  }
  SubShader {
    Tags { "RenderType"="TransparentCutout" }
    Pass {
      ColorMask 0 Cull Off Offset 3, 3
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      sampler2D _MainTex;
      float4 _MainTex_ST;
      float _Cutoff;
      struct v2f { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
      v2f vert (appdata_base v) { v2f o; o.pos = UnityObjectToClipPos(v.vertex); o.uv = TRANSFORM_TEX(v.texcoord, _MainTex); return o; }
      float4 frag (v2f i) : SV_Target { clip(tex2D(_MainTex, i.uv).a - _Cutoff); return 0; }
      ENDCG
    }
  }
}
