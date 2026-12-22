// The lava, drawing how many texture samples it took (red, of 32): on the
// ground, and as a ribbon.
Shader "Hidden/Nova/CountLava" {
  Properties { _Up ("Up", Vector) = (0,1,0,600000) }
  SubShader {
    Tags { "Queue"="Geometry+20" "RenderType"="Transparent" }
    Pass {
      Tags { "LightMode"="ForwardBase" }
      Blend One Zero
      ZWrite Off
      Offset -1, -2
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #define NOVA_COUNT
      #include "../Nova/LavaOnGround.cginc"
      ENDCG
    }
  }
}
