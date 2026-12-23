// The sea, drawing how many texture samples it took (red, of 32), or with
// _Show 1 the waves' shares on the planes, 2 and 3 those of the two lays,
// 4 the foam's.
Shader "Hidden/Nova/CountSea" {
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
    _HazeDensity ("Haze density", Float) = 0
    _HazeScaleHeight ("Haze scale height", Float) = 5000
    _HazeColour ("Haze colour", Color) = (0.67,0.78,0.90,1)
    _Deep ("Deep water", Color) = (0.046,0.117,0.214,1)
    _Shallow ("Shallows", Color) = (0.100,0.243,0.349,1)
    _Clear ("Clear shallows, close to", Color) = (0.13,0.40,0.42,1)
    _SkyHigh ("Sky overhead", Color) = (0.16,0.24,0.42,1)
    _SkyLow ("Sky at the horizon", Color) = (0.56,0.72,0.84,1)
    _SkyDusk ("Sky toward a low Sun", Color) = (0.90,0.52,0.28,1)
    _Inside ("The eye is under water", Range(0,1)) = 0
    _Show ("What is drawn", Float) = 0
    _Below ("Inside the water", Color) = (0.0,0.20,0.29,1)
  }
  SubShader {
    Tags { "Queue"="AlphaTest" "RenderType"="Transparent" "IgnoreProjector"="True" }
    Pass {
      Name "FORWARD"
      Tags { "LightMode"="ForwardBase" }
      Blend One Zero
      Cull Off
      Offset 0, -2
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #define NOVA_COUNT
      #include "../Nova/Sea.cginc"
      ENDCG
    }
  }
}
