// Lava on Nova's ground, near the eye, and its light on the ground beside it.
// It is drawn over the patches that have some of it, with triangles of their
// own meshes and their vertices moved alike: the ground is at its level
// already.
//
// MESH, axes and centre the ground patch's (Terrain.shader)
//   POSITION, NORMAL   the ground's vertex
//   TEXCOORD0 xyz  the way to its place on the parent patch
//   TEXCOORD1      metres down the flow; metres right of its middle; m/s; crust
//   TEXCOORD2      edge_m, share, and both on the parent patch
//   TEXCOORD3 xyz  the way it flows (object); w: how far below the surface it
//                  hangs, a skirt's vertex, m
// PER PATCH (MaterialPropertyBlock)
//   _Morph, _Up    the ground's
//   _Above         the patch's centre above the sea's level, m
//   _FromLake xy   the patch's centre from the lake's middle along _East and
//                  _North, m
// PER PLANET
//   _East, _North  level at the lake (object), as long as 1
//   _LakeM         the lake's radius, which is metres down the flow at its rim
//   _Crust, _Relief, _Clock, _NearEnds, haze as LavaLook.cginc has them.
//
// It writes no depth. Lava is solid; the light on the ground is added to it.
// Texture samples a pixel: at most 13.
Shader "Nova/Lava" {
  Properties {
    _Crust ("Plates", 2D) = "gray" {}
    _Relief ("Relief", 2D) = "gray" {}
    _Morph ("Morph to parent", Range(0,1)) = 0
    _Up ("Up; distance from the planet's centre", Vector) = (0,1,0,600000)
  }
  SubShader {
    Tags { "Queue"="Geometry+20" "RenderType"="Transparent" "IgnoreProjector"="True" }
    Pass {
      Tags { "LightMode"="ForwardBase" }
      Blend One OneMinusSrcAlpha
      ZWrite Off
      Offset -1, -2
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #include "LavaOnGround.cginc"
      ENDCG
    }
  }
}
