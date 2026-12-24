// The depth of Nova's ground, before the ground itself is drawn. Each patch
// has this as a second material: no pixel of ground is worked out only to be
// covered by nearer ground, and while the ground fades (_Opacity below 1) the
// nearest is blended over the globe once, and what lies behind it (the far
// side of a hill, a skirt) not at all.
Shader "Nova/TerrainDepth" {
  Properties { _Morph ("Morph to parent", Range(0,1)) = 0 }
  SubShader {
    Tags { "Queue"="Geometry-1" "RenderType"="Opaque" "IgnoreProjector"="True" }
    Pass {
      ColorMask 0
      // A hair behind: the ground's own depth must pass. By no more of its
      // slope than a fiftieth of a pixel's: with all of it a skirt would show
      // through the edge it hangs from. With none a pixel on the far edge of
      // a triangle moved below may take that triangle's depth, a little past
      // the edge, where it is nearer than the ground: a hole one pixel wide.
      Offset 0.02, 1
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #include "UnityCG.cginc"
      float _Morph;
      struct appdata { float4 vertex : POSITION; float3 morph : TEXCOORD2; };
      float4 vert (appdata v) : SV_POSITION {
        v.vertex.xyz += v.morph * _Morph;
        float4 pos = UnityObjectToClipPos(v.vertex);
        // KSP draws what is beyond 400 m first, with a camera of its own, and
        // then what is nearer over it. Ground too near for the far camera
        // lies on its near plane here instead of being cut away: what it will
        // be drawn over is not drawn at all. A corner is only ever moved
        // away, so a triangle that crosses the plane hides no more than it
        // covers. Not so for the near camera, which draws last.
        if (_ProjectionParams.y > 1) {
          float nearest = UNITY_NEAR_CLIP_VALUE * 0.99999 * pos.w;
#if defined(UNITY_REVERSED_Z)
          pos.z = min(pos.z, nearest);
#else
          pos.z = max(pos.z, nearest);
#endif
        }
        return pos;
      }
      float4 frag () : SV_Target { return 0; }
      ENDCG
    }
  }
}
