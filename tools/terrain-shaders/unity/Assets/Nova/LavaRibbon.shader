// The streams of lava from farther off than the ground's patches can show
// them, to orbit and in the map: a ribbon along each stream's middle line
// (LavaRibbon in the client's LavaFlow.cs), as wide as the lava, and never
// under two pixels: then it is dimmed for being drawn too wide. Round it is
// the light a lens would spread.
//
// MESH, about the lake's middle, metres
//   POSITION       a node; NORMAL xyz: to the right of the flow, level
//   TEXCOORD0      side (-1, 1); past the end (-1, 0, 1); half width, m; crust
//   TEXCOORD1      metres down the flow; m/s; metres above the sea; 1: lake
//   TEXCOORD2 xyz  the way of the flow, down with it
// The object may be scaled (scaled space). _Up: up at the lake's middle, and
// its distance from the planet's centre, m. The rest is LavaLook.cginc's.
// _LakeM: the lake's radius, m, within which only the lake is drawn.
// _Left: how much of the lake the ground's edits left; under 1, _Cut has where
// (LavaMeshes.Cut).
// _Alone 1: no patches are drawn, near the eye or not.
//
// Its depth is a little nearer the eye than it is: far ground is coarse and
// stands before it in places. Texture samples a pixel: at most 7,
// and one more of a lake that an edit cut.
Shader "Nova/LavaRibbon" {
  Properties {
    _Crust ("Plates", 2D) = "gray" {}
    _Relief ("Relief", 2D) = "gray" {}
    _LakeM ("The lake's radius, m", Float) = 0
    _PlanetRadius ("Planet radius, m", Float) = 600000
    _Slant ("Samples along a slant", Float) = 2
    _Up ("Up; distance from the planet's centre", Vector) = (0,1,0,600000)
    _Cut ("How far a place is from where the lake is gone, m", 2D) = "white" {}
    _Left ("How much of the lake is left", Range(0,1)) = 1
    _Alone ("No patches are drawn", Range(0,1)) = 0
  }
  SubShader {
    Tags { "Queue"="Transparent-20" "RenderType"="Transparent" "IgnoreProjector"="True" }
    // First what is wholly lava hides the ground, which is brighter by day than
    // crust is. Twice over is no darker than once.
    Pass {
      Tags { "LightMode"="ForwardBase" }
      Blend Zero OneMinusSrcAlpha
      ZWrite Off
      Cull Off
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #define NOVA_HIDE
      #include "LavaFar.cginc"
      ENDCG
    }
    Pass {
      Tags { "LightMode"="ForwardBase" }
      // Nothing is added where the ribbon lies over itself, as in every bend
      // seen from far.
      BlendOp Max
      Blend One One
      ZWrite Off
      Cull Off
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #include "LavaFar.cginc"
      ENDCG
    }
  }
}
