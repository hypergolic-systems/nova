// Steam where lava meets the sea: puffs that rise, drift and thin out. Each is
// a square of the mesh that faces the eye; where it is and how large is worked
// out here from the time alone.
//
// MESH, about the lake's middle, metres
//   POSITION       the mouth, on the sea; NORMAL: up there
//   TEXCOORD0      the corner (-1 or 1, twice); the puff's number, 0 to 1;
//                  half the stream's width, m
// _Steam: LavaTime.Steam. _Wind: the way it drifts (object), as long as 1.
Shader "Nova/LavaSteam" {
  Properties {
    _Crust ("Plates", 2D) = "gray" {}
    _Relief ("Relief", 2D) = "gray" {}
    _Up ("Up; distance from the planet's centre", Vector) = (0,1,0,600000)
  }
  SubShader {
    Tags { "Queue"="Transparent+20" "RenderType"="Transparent" "IgnoreProjector"="True" }
    Pass {
      Tags { "LightMode"="ForwardBase" }
      Blend One OneMinusSrcAlpha
      ZWrite Off
      Cull Off
      CGPROGRAM
      #pragma target 3.5
      #pragma vertex vert
      #pragma fragment frag
      #include "LavaLook.cginc"
      float _Steam;
      float3 _Wind;

      struct appdata { float4 vertex : POSITION; float3 up : NORMAL; float4 puff : TEXCOORD0; };
      struct v2f {
        float4 pos : SV_POSITION;
        // The corner; its turn's place in the noise.
        float4 uv : TEXCOORD0;
        // How solid; the share of its life gone; metres above the sea; how
        // far in front.
        float4 puff : TEXCOORD1;
        float3 light : TEXCOORD2;
      };

      v2f vert (appdata v) {
        v2f o;
        float t = _Steam + v.puff.z, n = floor(t), f = t - n;
        n -= PERIODS * floor(n / PERIODS);
        float2 r = shift(n, v.puff.z * 7), r2 = shift(n + 3, v.puff.z * 5);
        float3 up = v.up, wind = normalize(_Wind - up * dot(_Wind, up)), beside = cross(up, wind);
        float half_m = v.puff.w, size = lerp(6 + 0.5 * half_m, 44 + half_m, pow(f, 0.7)) * lerp(0.7, 1.3, r2.x);
        float3 p = v.vertex.xyz + (beside * (r.x - 0.5) + wind * (r.y - 0.5)) * 2.4 * half_m
          + up * (3 + 85 * pow(f, 0.85) * lerp(0.7, 1.3, r2.y)) + wind * (85 * pow(f, 1.4)) + beside * (18 * f * (r2.x - 0.5));
        float3 eye = mul(unity_WorldToObject, float4(_WorldSpaceCameraPos, 1)).xyz;
        float away = distance(eye, p);
        float3 to = (eye - p) / away, x = normalize(cross(up, to)), y = cross(to, x);
        float turn = 6.2831853 * r.x + (r.y - 0.5) * 1.6 * f, cs = cos(turn), sn = sin(turn);
        float2 k = v.puff.xy;
        p += (x * k.x + y * k.y) * size;
        o.pos = UnityObjectToClipPos(float4(p, 1));
        o.uv = float4(k, float2(k.x * cs - k.y * sn, k.x * sn + k.y * cs) * 0.10 + r);
        float a = smoothstep(0, 0.10, f) * pow(1 - f, 1.3) * 0.70;
        a *= smoothstep(0.6, 2.0, away / size) * smoothstep(40000, 20000, away);
        o.puff = float4(a, f, dot(p - v.vertex.xyz, up), o.pos.w);
        // Lit through by the Sun, and from below by the lava while it is low.
        float3 sun = normalize(mul((float3x3)unity_WorldToObject, _WorldSpaceLightPos0.xyz));
        float set = dot(sun, up), night = night_of(up, sun);
        float3 ambient = max(ShadeSH9(float4(UnityObjectToWorldNormal(up), 1)), 0);
        float3 beam = _LightColor0.rgb * smoothstep(-0.06, 0.10, set);
        o.light = 0.86 * (beam * (0.50 + 0.20 * k.y + 0.22 * dot(x * k.x + y * k.y, sun)) + ambient * 1.3)
          + glow(0.62, night) * float3(1, 0.8, 0.7) * (exp(-4.5 * f) * (0.75 - 0.35 * k.y) * lerp(0.10, 0.75, night));
        return o;
      }
      float4 frag (v2f i) : SV_Target {
        once(i.puff.w);
        float r = dot(i.uv.xy, i.uv.xy);
        float n = tex2D(_Relief, i.uv.zw).a * 0.45 + tex2D(_Crust, i.uv.zw * 1.7).a * 0.55;
        // Eaten into from its rim, more as it thins.
        float a = saturate((1 - r) * 1.5 - (1 - n) * lerp(0.9, 1.5, i.puff.y));
        a = a * a * (3 - 2 * a) * i.puff.x * smoothstep(0, 7, i.puff.z);
        return float4(i.light * (0.75 + 0.45 * n), 1) * a;
      }
      ENDCG
    }
  }
}
