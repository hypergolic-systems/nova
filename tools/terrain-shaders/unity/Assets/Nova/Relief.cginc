// A patch's relief: the ground's slopes and colour finer than its triangles,
// made by nova-terrain from its own heights (relief.rs) and laid over it.
// Nova/Terrain calls relief() once, before anything else that wants the
// normal or the shares, and relief_pair() once it has its two grounds. Two samples a pixel; none where a patch has none.
//
// PER PATCH (MaterialPropertyBlock; ReliefFrame.cs works out the vectors)
//   _ReliefColour  Texture2D BC3, _ReliefLean  Texture2D BC5, clamped.
//   _ReliefU, _ReliefV, _ReliefW   (U.p + U.w, V.p + V.w) / (W.p + 1) are the
//                  texture's coordinates at a place p of the patch.
//   _ReliefX, _ReliefY   the axes the normal leans along (object). Their w:
//                  how much of the relief there is, 0 (none, the default) to
//                  1; and by how many levels it is blurred: the patch's
//                  _Morph where it is its own, so that it is its parent's
//                  when it is swapped for it.
#ifndef NOVA_RELIEF_INCLUDED
#define NOVA_RELIEF_INCLUDED

sampler2D _ReliefColour, _ReliefLean;
float4 _ReliefU, _ReliefV, _ReliefW, _ReliefX, _ReliefY;

// Whether there is any. `n`: the normal (object, unit). `w0`, `w1`: the
// materials' shares, which sum to 1; rock on steep ground is already in the
// relief's. `tint`: the ground's colour, linear.
bool relief (float3 at, inout float3 n, inout float4 w0, inout float4 w1, inout float3 tint) {
  float much = _ReliefX.w;
  [branch] if (much <= 0) return false;
  float3 p = float3(dot(_ReliefU.xyz, at) + _ReliefU.w, dot(_ReliefV.xyz, at) + _ReliefV.w, dot(_ReliefW.xyz, at) + 1);
  float4 uv = float4(p.xy / p.z, 0, _ReliefY.w);
  TAKES(2)
  float4 c = tex2Dbias(_ReliefColour, uv);
  float2 lean = tex2Dbias(_ReliefLean, uv).xy * 2 - 1;

  float3 fine = _ReliefX.xyz * lean.x + _ReliefY.xyz * lean.y + cross(_ReliefX.xyz, _ReliefY.xyz) * sqrt(max(1 - dot(lean, lean), 0.01));
  n = normalize(lerp(n, fine, much));

  // nova_terrain_ffi's relief.rs.
  float2 share = c.rg * 0.80 + 0.06;
  tint = lerp(tint, float3(share, max(1 - share.x - share.y, 0)) * (3 * c.a * c.a), much);

  // Rock takes the place of the rest, and the rest of rock.
  float soft = dot(w0, 1) + w1.y + w1.z, hard = w1.x + w1.w;
  float rock = lerp(hard, c.b, much);
  w1.x += hard < 1e-3;
  w1.xw *= rock / max(w1.x + w1.w, 1e-3);
  float k = (1 - rock) / max(soft, 1e-3);
  w0 *= k;
  w1.yz *= k;
  // Where the patch's own corners know of nothing but rock.
  w0.x += (1 - rock) * (soft < 1e-3);
  return true;
}

// The shares of the two grounds that are drawn, whose colours are `a` and
// `b`, as the relief's colour has them: the corners' are a cell wide, and what
// is worked out from both would count the difference twice. A ground with no
// share by the corners gets none, so that nothing jumps where another takes
// its place.
// `from`: the first's share in the tint as it is, and how much of a change
// from that the tint is to follow.
float2 relief_pair (float2 pair, float3 tint, float3 a, float3 b, out float2 from) {
  float3 way = a - b;
  float apart = dot(way, way), much = _ReliefX.w, known = saturate(pair.y * 8);
  float x = lerp(pair.x, saturate(dot(tint - b, way) / max(apart, 1e-6)), much * saturate(apart * 4000));
  from = float2(x, lerp(1, known, much));
  x = lerp(pair.x, x, known);
  return float2(x, 1 - x);
}
#endif
