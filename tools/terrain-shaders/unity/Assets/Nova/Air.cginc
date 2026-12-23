// The air between the eye and what Nova draws: ground, sea, lava. It is the
// sky's own light, stopped where the ground is: stock's sky (its shader
// AtmosphereFromGround, O'Neil's scattering) adds up what the air scatters
// along a line of sight to the top of the air, and this adds up the same to
// the ground. So its colour follows the Sun and the time of day as the sky's
// does, it is nothing where there is no air, and far ground goes toward the
// colour of the sky over it.
//
// Worked out for each vertex (some 130 instructions), and laid on a pixel
// with 7. No texture.
//
// PER PLANET (Material; the client's Air.cs sets all three). With none of
// them set there is no air.
//   _AirShape    x: 1 / the height it thins over, 1/m; y: the radius it is
//                counted from; z: that of its top; w: 1 / (z - y)
//   _AirScatter  xyz: light scattered by the air's molecules, by colour;
//                w: by its dust
//   _AirLoss     xyz: light lost, by colour, as a power of 2; w: how much of
//                the air near by is drawn
#ifndef NOVA_AIR_INCLUDED
#define NOVA_AIR_INCLUDED

float4 _AirShape, _AirScatter, _AirLoss;

// How much air the Sun's light comes through to a place, the Sun's height
// there `high` (the sine): O'Neil's fit, as stock's sky has it. 1 overhead;
// past counting once the Sun is well down.
float air_overhead (float high) {
  float x = 1 - high;
  return exp(min(-0.00287 + x * (0.459 + x * (3.83 + x * (-6.80 + x * 5.25))), 60));
}

// From `eye` to `at`, both about the planet's centre, with `sun` toward the
// Sun, all in the same axes. xyz: the light the air adds, as seen; w: how
// much air there is on the way.
float4 air_between (float3 eye, float3 at, float3 sun) {
  float3 way = at - eye;
  float far = max(length(way), 1e-3);
  way /= far;
  // From above it, only what is within it.
  float b = dot(eye, way), within = b * b - dot(eye, eye) + _AirShape.z * _AirShape.z;
  if (_AirShape.w <= 0 || within <= 0) return 0;
  within = sqrt(within);
  float from = max(-b - within, 0), piece = max(min(far, within - b) - from, 0) / 4;
#ifdef NOVA_AIR_SKY
  float much = _AirShape.w;
#else
  // KSP's planets are small: hills stand 10 km off and the horizon is seldom
  // past 50, so the sky just over it has several times the air before it that
  // the ground just under it has. As it is, hills would be hidden or the
  // horizon a hard edge: so less air near by, and more toward a far horizon.
  // Not so much away from a low Sun, where the sky is dimmer than the ground's
  // air would be.
  float way_in = saturate(piece * _AirShape.w * 0.5), behind = saturate(-dot(way, sun));
  behind *= behind;
  float much = (_AirLoss.w + 1.6 * way_in * way_in * (1 - 0.4 * behind * behind)) * _AirShape.w;
#endif
  // Three of four pieces, as stock's sky is added up: with all four the
  // ground at the horizon would be brighter than the sky over it.
  float3 lit = 0;
  float passed = 0;
  for (int k = 0; k < 3; k++) {
    float3 p = eye + way * (from + piece * (k + 0.5));
    float r = length(p);
    float thick = exp(-abs(r - _AirShape.y) * _AirShape.x), air = thick * piece * much;
    float over = 0.25 * thick * air_overhead(dot(sun, p) / r);
    lit += air * exp2(-_AirLoss.xyz * (passed + 0.5 * air + over));
    passed += air;
  }
  // Molecules scatter forward and back alike, dust forward.
  float c = dot(way, sun), both = 1 + c * c, dust = 1.7225 - 1.7 * c;
  float3 light = saturate(lit * (0.75 * both * _AirScatter.xyz + 0.152893 * both / (dust * sqrt(dust)) * _AirScatter.w));
  return float4(1 - exp2(-2.5 * light), passed);
}

// `seen` (as a screen has it) behind that air. Light adds up as light: what
// the screen shows of the two never passes white. `solid`: of a thing seen
// through, how much of it hides what is behind, by which it is multiplied.
float3 through_air (float3 seen, float4 air, float solid) {
  return seen * (1 - air.rgb) * exp2(-_AirLoss.xyz * air.w) + air.rgb * solid;
}

// The Sun's own light once the air has had its share, over what it is at
// noon: warm where it stands low. For what is far off alone: KSP lights its
// own buildings and craft white at any hour, and ground beside them with
// them. `at` is about the planet's centre.
float air_low_sun (float3 at, float3 sun, float away) {
  if (_AirShape.w <= 0) return 0;
  float r = length(at), thick = exp(-abs(r - _AirShape.y) * _AirShape.x);
  return 0.25 * thick * min(air_overhead(dot(sun, at) / r) - 1, 40) * smoothstep(1500, 9000, away);
}
float3 sunlight_through (float low_sun) { return exp2(-_AirLoss.xyz * low_sun); }
#endif
