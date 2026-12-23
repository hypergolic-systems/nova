// The lava's ribbon, drawing how many texture samples it took (red, of 32).
Shader "Hidden/Nova/CountLavaLine" {
  Properties {
    _Up ("Up", Vector) = (0,1,0,600000)
    _Slant ("", Float) = 2
    _Part ("", Float) = 0
    _Alone ("", Float) = 0
    _Left ("", Float) = 1
    _LakeM ("", Float) = 0
    _PlanetRadius ("", Float) = 600000
  }
  SubShader {
    Tags { "Queue"="Transparent-20" "RenderType"="Transparent" }
    Pass {
      Tags { "LightMode"="ForwardBase" }
      Blend One Zero
      ZWrite Off
      Cull Off
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #define NOVA_COUNT
      #include "../Nova/LavaFar.cginc"
      ENDCG
    }
  }
}
