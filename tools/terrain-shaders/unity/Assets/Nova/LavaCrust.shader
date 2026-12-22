// The lava's skin, drawn once into two square textures that repeat, each
// LAVA_TILE (LavaLook.cginc) metres across.
//   pass 0, _Crust   r: how far from a crack between two plates, 0 to 1;
//                    g: the plate's own number, 0 to 1, spread evenly;
//                    b: how far from its finer cracks; a: slow noise.
//   pass 1, _Relief  rg: the slope of the folds and grain, across and along,
//                    halved about 0.5; b: their height; a: fine noise.
Shader "Nova/LavaCrust" {
  SubShader {
    Cull Off ZTest Always ZWrite Off
    CGINCLUDE
    #pragma target 3.5
    #include "UnityCG.cginc"
    uint mixed (uint3 v) {
      v = v * 1664525u + 1013904223u;
      v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
      v ^= v >> 16u;
      v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
      return v.x ^ v.z;
    }
    // Of a cell of a lattice that repeats every `n`.
    float2 cell (float2 c, float n, uint seed) {
      c -= n * floor((c + 0.5) / n);
      uint h = mixed(uint3((uint)(c.x + 0.5), (uint)(c.y + 0.5), seed));
      return float2(h & 65535u, h >> 16u) / 65535.0;
    }
    float noise (float2 uv, float n, uint seed) {
      float2 x = uv * n, i = floor(x), f = x - i;
      f = f * f * f * (f * (f * 6 - 15) + 10);
      return lerp(lerp(cell(i, n, seed).x, cell(i + float2(1, 0), n, seed).x, f.x),
        lerp(cell(i + float2(0, 1), n, seed).x, cell(i + float2(1, 1), n, seed).x, f.x), f.y);
    }
    float cloud (float2 uv, float n, uint seed, int octaves) {
      float sum = 0, most = 0, a = 1;
      for (int k = 0; k < octaves; k++) { sum += a * noise(uv, n, seed + k); most += a; a *= 0.55; n *= 2; }
      return sum / most;
    }
    // Plates: how far a place is from the border of the one it is in, in
    // plates, and the plate's number.
    float2 plates (float2 uv, float n, uint seed) {
      float2 x = uv * n, i = floor(x), f = x - i, to = 0, of = 0;
      float least = 9;
      for (int b = -1; b <= 1; b++) for (int a = -1; a <= 1; a++) {
        float2 g = float2(a, b), r = g + 0.12 + 0.76 * cell(i + g, n, seed) - f;
        if (dot(r, r) < least) { least = dot(r, r); to = r; of = g; }
      }
      float border = 9;
      for (int d = -2; d <= 2; d++) for (int c = -2; c <= 2; c++) {
        float2 g = of + float2(c, d), r = g + 0.12 + 0.76 * cell(i + g, n, seed) - f;
        if (dot(to - r, to - r) > 1e-5) border = min(border, dot(0.5 * (to + r), normalize(r - to)));
      }
      return float2(border, cell(i + of, n, seed + 1000u).x);
    }
    // Torn edges: the place is moved a little by noise first.
    float2 torn (float2 uv, float n, float much, uint seed) {
      return uv + (float2(cloud(uv, n, seed, 4), cloud(uv, n, seed + 50u, 4)) - 0.5) * much / n;
    }
    float folds (float2 uv) {
      // Ropes: folds pushed up across the flow, bent downstream.
      float2 w = torn(uv, 8, 1.6, 300u);
      float rope = 0.5 + 0.5 * sin(6.2831853 * (w.y * 40 + 5 * cloud(uv, 9, 340u, 3)));
      rope = 1 - (1 - rope) * (1 - rope);
      float ropy = smoothstep(0.50, 0.68, cloud(uv, 7, 360u, 3));
      return 0.22 * lerp(0.5, rope, ropy) + 0.78 * cloud(torn(uv, 40, 1.0, 390u), 24, 380u, 6);
    }
    ENDCG
    Pass {
      CGPROGRAM
      #pragma vertex vert_img
      #pragma fragment frag
      float4 frag (v2f_img i) : SV_Target {
        float2 p = plates(torn(i.uv, 14, 1.5, 7u), 9, 11u), q = plates(torn(i.uv, 24, 1.2, 77u), 22, 21u);
        return float4(saturate(p.x * 2.4), p.y, saturate(q.x * 2.4), saturate(cloud(i.uv, 4, 91u, 5) * 2 - 0.5));
      }
      ENDCG
    }
    Pass {
      CGPROGRAM
      #pragma vertex vert_img
      #pragma fragment frag
      float4 frag (v2f_img i) : SV_Target {
        const float e = 1.0 / 1024;
        float h = folds(i.uv);
        float2 s = float2(folds(i.uv + float2(e, 0)) - folds(i.uv - float2(e, 0)), folds(i.uv + float2(0, e)) - folds(i.uv - float2(0, e)));
        return float4(saturate(0.5 + 3.0 * s), h, cloud(i.uv, 64, 401u, 4));
      }
      ENDCG
    }
  }
}
