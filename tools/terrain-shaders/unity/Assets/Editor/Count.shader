// The base pass, drawing how many texture samples it took (red, of 32).
Shader "Hidden/Nova/Count" {
  // Terrain.shader's: a property missing here would read as 0.
  Properties {
    _Albedo ("Albedo, height in alpha", 2DArray) = "" {}
    _Normal ("Normals", 2DArray) = "" {}
    _Noise ("Random numbers", 3D) = "" {}
    _Morph ("Morph to parent", Range(0,1)) = 0
    _TexOffset ("Centre from the planet's, wrapped", Vector) = (0,0,0,0)
    _Up ("Up; distance from the planet's centre", Vector) = (0,1,0,600000)
    _PlanetRadius ("Planet radius", Float) = 600000
    _RockSlope ("Rock begins, rock is all (cosines)", Vector) = (0.86,0.68,0,0)
    _RockShade ("Rock darkens", Vector) = (0.84,0.36,0.42,0)
    _Beds ("Beds", Float) = 1
    _Detail ("Texture contrast", Range(0,2)) = 1
    _NormalStrength ("Relief of the textures", Range(0,2)) = 1
    _Opacity ("Opacity", Range(0,1)) = 1
    _HazeDensity ("Haze density", Float) = 0
    _HazeScaleHeight ("Haze scale height", Float) = 5000
    _HazeColour ("Haze colour", Color) = (0.67,0.78,0.90,1)
  }
  SubShader { Pass {
    Tags { "LightMode"="ForwardBase" }
    CGPROGRAM
    #pragma target 3.5
    #pragma require 2darray
    #pragma vertex vert
    #pragma fragment base
    #define NOVA_COUNT
    #include "../Nova/NovaTerrain.cginc"
    ENDCG
  } }
}
