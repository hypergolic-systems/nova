// Nova's ground, from 2 m to orbit. Forward rendering, gamma colour space
// (KSP's); the bundle must be built in a gamma project.
//
// MESH, in body-fixed directions about the patch's centre, metres. The axes
// may be swizzled in any way, but everything marked (object) is in the same.
//   POSITION       the vertex (object)
//   NORMAL         its normal, unit (object)
//   TEXCOORD0 xyzw material weights 0 to 3
//   TEXCOORD1 xyzw material weights 4 to 7. They need not sum to 1.
//   TEXCOORD2 xyz  the vertex's place on the parent patch, minus its own.
//                  nova-terrain's PatchMesh.morph is the place itself:
//                  subtract the position.
//   TEXCOORD3 xyz  half of the parent patch's normal there, less its own
//                  (object; SNorm8 will do). Without it only places morph.
// Triangles are clockwise seen from the sky (Unity's front). nova-terrain's are
// anticlockwise in right-handed axes, and still are once two axes are swapped
// for Unity: write (a, b, c) as (a, c, b). The patch's transform may turn and
// move; its scale must be 1. Renderer bounds must hold the parent's shape too.
// Place, normal and slope morph; the weights stay the patch's own, so what
// the ground is made of may change at once when a patch is swapped for its
// parent.
//
// Material 4 is what steep ground becomes, on every planet, whatever the
// weights say. Keep rock there.
//
// PER PATCH (MaterialPropertyBlock)
//   _Morph      float  0: own shape; 1: the parent's.
//   _TexOffset  vector xyz: the patch's centre from the planet's (object),
//               each component wrapped in double precision to [0, 12500):
//               x - 12500 * floor(x / 12500). Any other period shows seams.
//   _Up         vector xyz: up at the patch's centre, unit (object).
//               w: the centre's distance from the planet's, metres.
//
// PER PLANET (Material)
//   _Albedo, _Normal   Texture2DArray, from the bundle: "Albedo", "Normal".
//   _Noise      Texture3D, from the bundle: "Noise".
//   _Palette    vector[8] (SetVectorArray)  recipe.rs `palette`, as it is
//               there (linear). It is the mean colour of the ground.
//   _LayerOf    float[8] (SetFloatArray)  the texture layer of each material:
//               the numbers of the client's GroundLayer.cs, chosen in the
//               planet's own file beside it. Known here by number: 0 to 2
//               are what grows, seen from tens of metres and farther as 11 to
//               13, which the shader takes by itself; 4 is rock.
//   _PlanetRadius  float, metres: altitude 0, for the haze and
//               for how low the Sun may stand (lower, seen from a height).
//   _RockSlope  vector xy: the cosine of the slope where rock begins, and
//               where it is all rock. terrain-view's are the default.
//   _Detail, _NormalStrength   floats; 1 is as designed, 0 is off.
//   Arrays have no default and are not saved in a material: a planet whose
//   arrays are not set is black. Changing a material's shader loses them:
//   set them again after it.
//
// ALL PATCHES (Material, or Shader.SetGlobal*)
//   _Opacity    float  1: ground; 0: only the globe behind it shows. The
//               client works it out from the camera's altitude. The globe
//               must be drawn before the ground. At 0 a patch still writes
//               depth and casts shadows: switch its renderer off.
//   The shadows of craft from maps of their own: CraftShadow.cginc. With
//   them the renderers must not receive Unity's shadow, and the shader's
//   maximumLOD is 300: Unity then draws no depth of the ground. At 600 it
//   does, and the ground takes Unity's shadow like anything else.
//   Give each renderer a second material, of Nova/TerrainDepth: without it
//   ground shows through ground between the two, and hidden ground costs as
//   much as what is seen.
//   _RockShade  vector xyz: nova_terrain::bake::ROCK_SHADE, how rock darkens
//               with its slope.
//   _Beds       float, 0 to 1: beds of lighter and darker rock in faces.
//   _Patches    float, 0 to 1: grass, wood, dry grass and sand lie in patches
//               and are not blended (Cover.cginc). With NOVA_PLAIN only.
//   _LawnAt, _Lawn   where stock's lawns are, and their grass (Cover.cginc).
//   _DarkRock   float, 1: material 7 is a rock too, which steep ground keeps
//               its share of (nova_terrain's Planet::dark_rock); 0: it is not.
//   _AirShape, _AirScatter, _AirLoss   the air: Air.cginc.
//   Under water, in place of the air:
//   _HazeDensity      float, 1/m at altitude 0; 0 is off (the default).
//   _HazeScaleHeight  float, metres.
//   _HazeColour       colour as seen (gamma), lit by the Sun.
//
//   NOVA_PLAIN  keyword: for weak graphics cards. Textures have no relief and
//               do not blend from one material to the next; colours do.
//
// Texture samples a pixel in the base pass, _Noise and the relief among them:
// 28 at most in the views of views.sh and 4 to 11 in the mean (build.sh draw
// counts them).
Shader "Nova/Terrain" {
  Properties {
    _Albedo ("Albedo, height in alpha", 2DArray) = "" {}
    _Normal ("Normals", 2DArray) = "" {}
    _Noise ("Random numbers", 3D) = "" {}
    _Morph ("Morph to parent", Range(0,1)) = 0
    _TexOffset ("Centre from the planet's, wrapped", Vector) = (0,0,0,0)
    _Up ("Up; distance from the planet's centre", Vector) = (0,1,0,600000)
    _PlanetRadius ("Planet radius", Float) = 600000
    _RockSlope ("Rock begins, rock is all (cosines)", Vector) = (0.86,0.68,0,0)
    _RockShade ("Rock begins to darken, is darkest (cosines), what is left", Vector) = (0.84,0.36,0.42,0)
    _Beds ("Beds in steep rock", Range(0,1)) = 0
    _DarkRock ("Material 7 is rock too", Range(0,1)) = 0
    _Patches ("What grows is in patches", Range(0,1)) = 0
    _LawnAt ("Stock's lawns", Vector) = (0,0,0,0)
    _Lawn ("Their grass over ours", Vector) = (1,1,1,0)
    _Detail ("Texture contrast", Range(0,2)) = 1
    _NormalStrength ("Relief of the textures", Range(0,2)) = 1
    _Opacity ("Opacity", Range(0,1)) = 1
    _AirShape ("The air's shape (Air.cginc)", Vector) = (0,0,0,0)
    _AirScatter ("What the air scatters", Vector) = (0,0,0,0)
    _AirLoss ("What the air takes", Vector) = (0,0,0,0)
    _HazeDensity ("Haze density", Float) = 0
    _HazeScaleHeight ("Haze scale height", Float) = 5000
    _HazeColour ("Haze colour", Color) = (0.67,0.78,0.90,1)
  }
  SubShader {
    LOD 600
    Tags { "Queue"="Geometry" "RenderType"="Opaque" "IgnoreProjector"="True" }
    Pass {
      Name "FORWARD"
      Tags { "LightMode"="ForwardBase" }
      // As stock's ground fades: over the globe, which is drawn before it.
      Blend SrcAlpha OneMinusSrcAlpha
      CGPROGRAM
      #pragma target 3.5
      #pragma require 2darray
      #pragma vertex vert
      #pragma fragment base
      #pragma multi_compile_fwdbase nolightmap nodirlightmap nodynlightmap
      #pragma multi_compile_local __ NOVA_PLAIN
      #include "NovaTerrain.cginc"
      ENDCG
    }
    Pass {
      Name "FORWARD_DELTA"
      Tags { "LightMode"="ForwardAdd" }
      Blend One One
      ZWrite Off
      CGPROGRAM
      #pragma target 3.5
      #pragma require 2darray
      #pragma vertex vert
      #pragma fragment add
      #pragma multi_compile_fwdadd_fullshadows
      #define NOVA_ONE_TAP
      #include "NovaTerrain.cginc"
      ENDCG
    }
    Pass {
      Name "SHADOWCASTER"
      Tags { "LightMode"="ShadowCaster" }
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #pragma multi_compile_shadowcaster
      #include "UnityCG.cginc"
      float _Morph;
      struct appdata { float4 vertex : POSITION; float3 normal : NORMAL; float3 morph : TEXCOORD2; };
      struct v2f { V2F_SHADOW_CASTER; };
      v2f vert (appdata v) {
        v2f o;
        v.vertex.xyz += v.morph * _Morph;
        TRANSFER_SHADOW_CASTER_NORMALOFFSET(o)
        return o;
      }
      float4 frag (v2f i) : SV_Target { SHADOW_CASTER_FRAGMENT(i) }
      ENDCG
    }
  }
  // The same, but it is not there when Unity draws the depth of what casts and
  // takes its shadows (CraftShadow.cs).
  SubShader {
    LOD 300
    Tags { "Queue"="Geometry" "RenderType"="Opaque" "IgnoreProjector"="True" }
    Pass {
      Name "FORWARD"
      Tags { "LightMode"="ForwardBase" }
      // As stock's ground fades: over the globe, which is drawn before it.
      Blend SrcAlpha OneMinusSrcAlpha
      CGPROGRAM
      #pragma target 3.5
      #pragma require 2darray
      #pragma vertex vert
      #pragma fragment base
      #pragma multi_compile_fwdbase nolightmap nodirlightmap nodynlightmap
      #pragma multi_compile_local __ NOVA_PLAIN
      #include "NovaTerrain.cginc"
      ENDCG
    }
    Pass {
      Name "FORWARD_DELTA"
      Tags { "LightMode"="ForwardAdd" }
      Blend One One
      ZWrite Off
      CGPROGRAM
      #pragma target 3.5
      #pragma require 2darray
      #pragma vertex vert
      #pragma fragment add
      #pragma multi_compile_fwdadd_fullshadows
      #define NOVA_ONE_TAP
      #include "NovaTerrain.cginc"
      ENDCG
    }
  }
}
