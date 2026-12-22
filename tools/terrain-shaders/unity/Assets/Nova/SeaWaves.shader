// Draws the textures Nova/Sea is made of (Graphics.Blit, no source).
// Pass 0: one tile of waves as they stand now (plugins/Nova.Client/Planet/
//   SeaWaves.cs, Height): r height, g and b slope along u and v, a the
//   slope's square.
//     _Wave    vector[24]  x, y: turns across the tile; z: height, m; w: phase
//     _Count   float       how many
//     _Size    float       the tile's side, m
//     _Choppy  float       SeaWaves.Tile.Chop
// Pass 1: once: r foam, g slow noise from 0 to 1.
Shader "Hidden/Nova/SeaWaves" {
  SubShader {
    Cull Off ZWrite Off ZTest Always
    CGINCLUDE
    #pragma target 3.5
    #include "UnityCG.cginc"
    struct v2f { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
    v2f vert (appdata_img v) {
      v2f o;
      o.pos = UnityObjectToClipPos(v.vertex);
      o.uv = v.texcoord;
      return o;
    }
    ENDCG
    Pass {
      CGPROGRAM
      #pragma vertex vert
      #pragma fragment frag
      float4 _Wave[24];
      float _Count, _Size, _Choppy;
      #define TURN 6.28318530718
      float4 frag (v2f i) : SV_Target {
        float2 moved = 0;
        float3 more = 0;
        int n = (int)_Count, k;
        [branch] if (_Choppy > 0) {
          for (k = 0; k < n; k++) {
            float2 way = _Wave[k].xy;
            float q = length(way), s, c;
            way /= q;
            sincos(TURN * dot(_Wave[k].xy, i.uv) + _Wave[k].w, s, c);
            moved += way * (_Choppy * _Wave[k].z * s);
            more += float3(way.x * way.x, way.x * way.y, way.y * way.y) * (_Choppy * _Wave[k].z * TURN * q / _Size * c);
          }
        }
        float2 at = i.uv + moved / _Size, g = 0;
        float h = 0;
        for (k = 0; k < n; k++) {
          float s, c;
          sincos(TURN * dot(_Wave[k].xy, at) + _Wave[k].w, s, c);
          h += _Wave[k].z * c;
          g -= _Wave[k].xy * (TURN / _Size * _Wave[k].z * s);
        }
        g = float2(g.x * (1 + more.x) + g.y * more.y, g.x * more.y + g.y * (1 + more.z));
        return float4(h, g, dot(g, g));
      }
      ENDCG
    }
    Pass {
      CGPROGRAM
      #pragma vertex vert
      #pragma fragment frag
      uint hash (uint3 v) {
        v = v * 1664525u + 1013904223u;
        v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
        v ^= v >> 16u;
        v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
        return v.x ^ v.z;
      }
      float2 random (int2 c, int cells, uint seed) {
        c = c - cells * (int2)floor(((float2)c + 0.5) / cells);
        uint h = hash(uint3((uint)c.x, (uint)c.y, seed));
        return float2(h & 1023u, (h >> 10u) & 1023u) / 1023.0;
      }
      // Near the walls between cells of points thrown at random: a net.
      float net (float2 uv, int cells, uint seed) {
        float2 x = uv * cells;
        int2 at = (int2)floor(x);
        float a = 9, b = 9;
        for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) {
          int2 c = at + int2(i, j);
          float d = distance((float2)c + random(c, cells, seed), x);
          if (d < a) { b = a; a = d; } else b = min(b, d);
        }
        return b - a;
      }
      float noise (float2 uv, int cells, uint seed) {
        float2 x = uv * cells, f = frac(x);
        int2 at = (int2)floor(x);
        f = f * f * (3 - 2 * f);
        float4 v = float4(random(at, cells, seed).x, random(at + int2(1, 0), cells, seed).x, random(at + int2(0, 1), cells, seed).x, random(at + int2(1, 1), cells, seed).x);
        return lerp(lerp(v.x, v.y, f.x), lerp(v.z, v.w, f.x), f.y);
      }
      float4 frag (v2f i) : SV_Target {
        float slow = 0.4 * noise(i.uv, 4, 1u) + 0.3 * noise(i.uv, 8, 2u) + 0.17 * noise(i.uv, 16, 3u) + 0.13 * noise(i.uv, 32, 4u);
        // The net is bent, or it is honeycomb.
        float2 bent = i.uv + 0.045 * (float2(noise(i.uv, 8, 5u), noise(i.uv, 8, 6u)) - 0.5) + 0.02 * (float2(noise(i.uv, 24, 7u), noise(i.uv, 24, 8u)) - 0.5);
        float foam = 0.65 * smoothstep(0.34, 0.0, net(bent, 9, 9u)) + 0.45 * smoothstep(0.38, 0.0, net(bent, 21, 10u));
        foam = saturate(foam * (0.45 + 1.1 * noise(i.uv, 7, 11u)));
        return float4(foam, saturate((slow - 0.5) * 1.6 + 0.5), 0, 1);
      }
      ENDCG
    }
  }
}
