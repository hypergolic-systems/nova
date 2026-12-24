// Nova's sea, from the surface to orbit: drawn with the ground's own patches
// (Terrain.shader has their mesh), each vertex set on the sea's level over
// its ground. So the sea is as finely cut as the ground, every pixel of it
// knows how deep its water is from the very ground that is drawn there, and
// the shore needs no depth buffer: it is where that depth is nothing.
//
// PER PATCH (MaterialPropertyBlock)
//   _Morph, _TexOffset, _Up   as the ground's.
//   _Above      float  the patch's centre above the sea's level, metres,
//               worked out in double precision.
//   _Skirts     float  1: the patch's skirts, which hide the hair between
//               patches, are deep; 0 where the bed is seen: a part of a pixel.
//   The mesh's bounds must hold the sea's level over it.
//
// THE SEA (Material); the client's Sea.cs sets all of it
//   _Swell, _Chop, _Ripple    the tiles of waves SeaWaves.shader draws every
//               frame: height, slope along the tile's u and v, and the
//               slope's square, so that what a smaller mip has lost of the
//               slopes is known and becomes roughness.
//   _Lay        vector[3]  how each is laid (SeaWaves.Tile: AX AY BX BY).
//   _Lace       static: r foam, g slow noise.
//   _Rough      vector  the mean square slope of each tile, and of what is
//               finer than all of them.
//   _Reach      vector  how far, m, the swell, the chop, the ripples and foam
//               are drawn; farther off the waves are roughness.
//   _Slant      float  the most samples of a texture along a slant.
//   _Surf       float  0 to 1: how far the waves at the shore have come.
//   _PlanetRadius, _Opacity, and the air: Air.cginc
//               as the ground's.
//   _Deep, _Shallow   the water's colour as seen (gamma), in full sun: over
//               deep and shallow ground, as the globe has them
//               (nova_terrain::bake), and _Clear, clear water close to.
//   _Sand       the bed clear water is taken to lie on, as seen: the ground's
//               strand, so that its colour is right through the water.
//   _Sky        the sky it mirrors, against KSP's over Kerbin, which the
//               shader knows by the Sun's height.
//   _NearEnds   float  the far plane of the nearer of KSP's two cameras,
//               which draws over the other's picture.
//   _Sun        float4 toward the Sun, in the world's axes, and 1. KSP puts
//               its light out when the Sun has set, and the sky still
//               shines. With 0 for its fourth it is where the light is.
//   _Samples    float  how many a pixel has (antialiasing).
//   _Inside     float  1: the eye is under the water, whose colour is _Below.
//   _Cull       CullMode  Back while the eye is well above the water: what
//               lies beyond the horizon turns its underside to the eye, and
//               fading would be a second layer. Off near it and under it.
//
// Drawn after the ground, over it; while it fades (_Opacity under 1) the
// client draws it before the ground instead, whose bed it then hides, so that
// only the globe shows through. It writes depth. It takes no shadow and
// no light but the Sun's and the ambient. Texture samples a pixel: at most
// 10 where the waves are laid on one plane, 15 on two, which is the most but
// in the band where two change places, 20
// (SeaTests counts them): 53 % and 47 % of the sphere (Sea.cginc, planes_of).
// Half as many from 3 km up, hardly any from 20.
Shader "Nova/Sea" {
  Properties {
    _Swell ("Swell", 2D) = "black" {}
    _Chop ("Chop", 2D) = "black" {}
    _Ripple ("Ripples", 2D) = "black" {}
    _Lace ("Foam, noise", 2D) = "gray" {}
    _Rough ("Mean square slopes", Vector) = (0.001,0.003,0.01,0.006)
    _Reach ("Swell, chop, ripples, foam: how far each is seen", Vector) = (25000,9000,700,30000)
    _Slant ("Most texture samples along a slant", Float) = 2
    _Surf ("Waves at the shore", Range(0,1)) = 0
    _Morph ("Morph to parent", Range(0,1)) = 0
    _TexOffset ("Centre from the planet's, wrapped", Vector) = (0,0,0,0)
    _Up ("Up; distance from the planet's centre", Vector) = (0,1,0,600000)
    _Above ("Centre above the sea", Float) = 0
    _Skirts ("Skirts", Range(0,1)) = 0
    _PlanetRadius ("Planet radius", Float) = 600000
    _Opacity ("Opacity", Range(0,1)) = 1
    _AirShape ("The air's shape (Air.cginc)", Vector) = (0,0,0,0)
    _AirScatter ("What the air scatters", Vector) = (0,0,0,0)
    _AirLoss ("What the air takes", Vector) = (0,0,0,0)
    _Deep ("Deep water", Color) = (0.046,0.117,0.214,1)
    _Shallow ("Shallows", Color) = (0.100,0.243,0.349,1)
    _Clear ("Clear shallows, close to", Color) = (0.16,0.50,0.52,1)
    _Sand ("Bed under clear water", Color) = (0.50,0.46,0.38,1)
    _Sky ("Sky, against Kerbin's", Color) = (1,1,1,1)
    _NearEnds ("Where the near camera's picture ends", Float) = 0
    _Sun ("Toward the Sun", Vector) = (0,0,0,0)
    _Samples ("Samples a pixel", Float) = 1
    _Inside ("The eye is under water", Range(0,1)) = 0
    [Enum(UnityEngine.Rendering.CullMode)] _Cull ("Cull", Float) = 0
    _Below ("Inside the water", Color) = (0.0,0.20,0.29,1)
  }
  SubShader {
    Tags { "Queue"="AlphaTest" "RenderType"="Transparent" "IgnoreProjector"="True" }
    Pass {
      Name "FORWARD"
      Tags { "LightMode"="ForwardBase" }
      // Its colour comes with the bed's share taken off already.
      Blend One OneMinusSrcAlpha
      Cull [_Cull]
      // Where sea and ground nearly meet far off, the sea is the one seen: it
      // leaves out by itself what is land.
      Offset 0, -2
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #include "Sea.cginc"
      ENDCG
    }
  }
}
