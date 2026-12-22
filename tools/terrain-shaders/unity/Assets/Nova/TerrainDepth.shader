// The depth of Nova's ground, before the ground itself is drawn. While it
// fades (_Opacity below 1) each patch is drawn with this as a second
// material, so that the nearest ground is blended over the globe once, and
// what lies behind it (the far side of a hill, a skirt) not at all.
Shader "Nova/TerrainDepth" {
  Properties { _Morph ("Morph to parent", Range(0,1)) = 0 }
  SubShader {
    Tags { "Queue"="Geometry-1" "RenderType"="Opaque" "IgnoreProjector"="True" }
    Pass {
      ColorMask 0
      // A hair behind: the ground's own depth must pass. Not by its slope: a
      // skirt would show through the edge it hangs from.
      Offset 0, 1
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #include "UnityCG.cginc"
      float _Morph;
      struct appdata { float4 vertex : POSITION; float3 morph : TEXCOORD2; };
      float4 vert (appdata v) : SV_POSITION {
        v.vertex.xyz += v.morph * _Morph;
        return UnityObjectToClipPos(v.vertex);
      }
      float4 frag () : SV_Target { return 0; }
      ENDCG
    }
  }
}
