// The shadows of craft from maps of their own, one fitted to each craft or
// group of craft (CraftShadow.cs draws them with CraftShadow.shader), side by
// side in one texture. The ground takes them (NovaTerrain.cginc), and so do
// the craft themselves (ScreenShadow.shader). For all of them
// (Shader.SetGlobal*):
//   _NovaShadowMap   the maps.
//   _NovaShadowTo    matrix[3]: from the world to each: xy its place in it, z
//                    how far down the Sun's ray, all 0 to 1. Beyond 1 is
//                    ground behind the craft, which is in its shadow still.
//   _NovaShadowTile  vector[3]: xy a map's corner in the texture, zw its size.
//   _NovaShadowReach vector[3]: x the square of how far from its middle a
//                    map has anything, of its size.
//   _NovaShadow      vector: x how many there are, 0: none; y how dark a
//                    shadow is; z a texel of a map, of its size; w 1: soft.
//   _NovaShadowEnd   vector: from here on, m from the camera, they fade, to
//                    nothing at y.
#ifndef NOVA_CRAFT_SHADOW
#define NOVA_CRAFT_SHADOW

UNITY_DECLARE_SHADOWMAP(_NovaShadowMap);
float4x4 _NovaShadowTo[3];
float4 _NovaShadowTile[3], _NovaShadowReach[3], _NovaShadow, _NovaShadowEnd;

// What of the Sun is left at `c`, a place in map `k`.
float craft_sun (float3 c, int k) {
  // Nothing is drawn at the far end, which is what a map is cleared to.
  float z = min(c.z, 0.99999);
#if defined(UNITY_REVERSED_Z)
  z = 1 - z;
#endif
  float4 tile = _NovaShadowTile[k];
  [branch] if (_NovaShadow.w < 0.5) return UNITY_SAMPLE_SHADOW(_NovaShadowMap, float3(tile.xy + c.xy * tile.zw, z));
  // Five texels wide, a tent, as Unity's softest: nine samples, each between
  // four texels.
  float2 t = c.xy / _NovaShadow.z, i = floor(t + 0.5), f = t - i;
  float3 wx = float3(4 - 3 * f.x, 7, 1 + 3 * f.x), wy = float3(4 - 3 * f.y, 7, 1 + 3 * f.y);
  float3 x = (i.x + float3((3 - 2 * f.x) / wx.x - 2, (3 + f.x) / wx.y, f.x / wx.z + 2)) * _NovaShadow.z * tile.z + tile.x;
  float3 y = (i.y + float3((3 - 2 * f.y) / wy.x - 2, (3 + f.y) / wy.y, f.y / wy.z + 2)) * _NovaShadow.z * tile.w + tile.y;
  float s = 0;
#define NOVA_TAP(a, b) s += wx.a * wy.b * UNITY_SAMPLE_SHADOW(_NovaShadowMap, float3(x.a, y.b, z));
  NOVA_TAP(x, x) NOVA_TAP(y, x) NOVA_TAP(z, x)
  NOVA_TAP(x, y) NOVA_TAP(y, y) NOVA_TAP(z, y)
  NOVA_TAP(x, z) NOVA_TAP(y, z) NOVA_TAP(z, z)
#undef NOVA_TAP
  return s / 144;
}

// The Sun's light at a place in the world, 0 to 1, as the craft leave it.
// Costs a few sums where no craft is between the place and the Sun.
float craft_shadow (float3 world) {
  float lit = 1;
  [loop] for (int k = 0; k < (int)_NovaShadow.x; k++) {
    float3 c = mul(_NovaShadowTo[k], float4(world, 1)).xyz;
    float2 off = c.xy - 0.5;
    [branch] if (dot(off, off) < _NovaShadowReach[k].x && c.z > 0) lit = min(lit, craft_sun(c, k));
  }
  [branch] if (lit < 1) {
    float far = saturate((distance(world, _WorldSpaceCameraPos) - _NovaShadowEnd.x) / (_NovaShadowEnd.y - _NovaShadowEnd.x));
    lit = 1 - (1 - lit) * _NovaShadow.y * (1 - far);
  }
  return lit;
}
#endif
