// A gas giant, drawn on a ball that holds it and its haze (GasGiant.cs): what
// is seen is worked out along each pixel's line of sight (GasGiant.cginc).
Shader "Nova/GasGiant" {
  Properties {
    _Base ("Clouds", CUBE) = "gray" {}
    _Storms ("Storms", CUBE) = "black" {}
    _Detail ("Small clouds", 2D) = "gray" {}
    [HideInInspector] _Cull ("Cull", Float) = 2
    // Stock's fader sets it (ScaledSpaceFader); it is not used.
    [HideInInspector] _Opacity ("Opacity", Float) = 1
  }
  SubShader {
    // After what is whole, so that its haze lies over moons and stars.
    Tags { "Queue"="Transparent-100" "RenderType"="Opaque" "IgnoreProjector"="True" }
    CGINCLUDE
      #include "UnityCG.cginc"
      #include "GasGiant.cginc"

      struct v2f {
        float4 pos : SV_POSITION;
        float3 way : TEXCOORD0;
        nointerpolation float3 eye : TEXCOORD1;
      };

      // The ball's mesh is GasGiant.Top planet radii big, whatever its scale.
      float _Size;

      v2f vert(appdata_base v) {
        v2f o;
        o.pos = UnityObjectToClipPos(v.vertex);
        float3 middle = float3(unity_ObjectToWorld[0].w, unity_ObjectToWorld[1].w, unity_ObjectToWorld[2].w);
        float3 x = float3(unity_ObjectToWorld[0].x, unity_ObjectToWorld[1].x, unity_ObjectToWorld[2].x);
        float3 y = float3(unity_ObjectToWorld[0].y, unity_ObjectToWorld[1].y, unity_ObjectToWorld[2].y);
        float3 z = float3(unity_ObjectToWorld[0].z, unity_ObjectToWorld[1].z, unity_ObjectToWorld[2].z);
        // To the planet's axes: turned back, and in its radii. Taken from the
        // camera first, which is what keeps it sharp close by.
        float scale = length(y);
        float3 off = (_WorldSpaceCameraPos - middle) / (scale * scale * _Size);
        o.eye = float3(dot(off, x), dot(off, y), dot(off, z));
        o.way = v.vertex.xyz / _Size - o.eye;
        return o;
      }

      float4 Look(v2f i, bool deck) {
        float l = length(i.way);
        float3 look = i.way / l, x = ddx(i.way) / l, y = ddy(i.way) / l;
        if (Decked(i.eye, look) != deck) { discard; return float4(0.0, 0.0, 0.0, 0.0); }
        return Shown(GasGiant(i.eye, look, x, y), i.pos.xy);
      }
      float4 Deck(v2f i) : SV_Target { return Look(i, true); }
      float4 Haze(v2f i) : SV_Target { return Look(i, false); }
    ENDCG

    // The planet, which hides what is behind it.
    Pass {
      Tags { "LightMode"="Always" }
      Blend One Zero
      ZWrite On
      Cull [_Cull]
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment Deck
      ENDCG
    }
    // Its shadow on its moons, where the game's settings ask for shadows.
    Pass {
      Tags { "LightMode"="ShadowCaster" }
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex Shadow
      #pragma fragment Nothing
      float4 Shadow(float4 at : POSITION) : SV_POSITION {
        at.xyz *= (1.0 + _Heights.x) * _Size / length(at.xyz);
        return UnityApplyLinearShadowBias(UnityObjectToClipPos(at));
      }
      float4 Nothing() : SV_Target { return 0; }
      ENDCG
    }
    // The haze past its edge, which does not: the Sun's glow is drawn later.
    Pass {
      Tags { "LightMode"="Always" }
      Blend One OneMinusSrcAlpha
      ZWrite Off
      Cull [_Cull]
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment Haze
      ENDCG
    }
  }
}
