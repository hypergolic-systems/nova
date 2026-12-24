// A gas giant from any distance, worked out along each pixel's line of sight:
// a deck of cloud, thin cloud and haze over it, and gloom beneath.
//
// Everything is in the planet's own axes (+Y north) and in planet radii, from
// its centre. Plain enough to be read as GLSL too (../../../preview.py), which
// draws it without Unity.
//
//   _Base    warmth, height of small clouds, turbulence, tone (bake/)
//   _Storms  warmth, tone, height, cover
//   _Detail  a tile, x along the wind: streaks, billows, wisps, heaps' height
//   _Jet     each jet, south to north: latitude, radians; how far it has
//            carried its clouds east, radians; how often the tile goes round
//            there
//   _Turn    the same turn's cosine and sine
//   _Strip   each strip of storms: the latitude it reaches up to; its turn's
//            cosine and sine
//   _Sun     toward the Sun; w: its strength
//   _Moon    moons that throw shadows: from the planet's centre; w: radius, 0 for none
//   _SunWide half the Sun's width in the sky, radians

#define JETS 16
#define STRIPS 6
#define MOONS 3
#define PI 3.14159265

samplerCUBE _Base;
samplerCUBE _Storms;
sampler2D _Detail;
uniform float4 _Jet[JETS];
uniform float4 _Turn[JETS];
uniform float4 _Strip[STRIPS];
uniform float4 _Sun;
uniform float4 _Moon[MOONS];
uniform float _SunWide;
// The deck's top, the haze's scale height, the mist's over the deck, and how
// high the thin cloud is over it.
uniform float4 _Heights;
// Colours, linear: a dark belt, the middle, a light zone; what warmth adds.
uniform float4 _Dark;
uniform float4 _Middle;
uniform float4 _Light;
uniform float4 _Warm;
// The haze: how much it takes straight down over the deck, by colour; w: the
// mist's. And its own colour.
uniform float4 _Haze;
uniform float4 _Glow;

// How often the tile goes up a radius, for its two sizes.
#define TILE_A 9.0
#define TILE_B 97.0
// And a third, only for an eye close over the clouds.
#define TILE_C 511.0
// The cubes' sides, and the tile's, in texels.
#define BASE_SIDE 2048.0
#define STORM_SIDE 1024.0
#define TILE_SIDE 1024.0
// How deep the gaps between the billows are, in radii: 4.5 km.
#define DEEP 0.00075
// Looks on the way down into one.
#define STEPS 6

// How much air there is along a line that starts r from the centre and goes up
// at a slope of cosine m >= 0, in what stands straight over it (Chapman's
// function; Schueler, GPU Gems 3's successor in GPU Pro 3).
float Air(float r, float h, float m) {
  float c = sqrt(PI * 0.5 * r / h);
  return c / ((c - 1.0) * m + 1.0);
}

// From an eye at height `up` over the deck's radius, on a line of slope m that
// leaves the planet: the same, with the air thinning by h.
float Along(float up, float r, float h, float m) {
  if (m >= 0.0) return exp(-up / h) * Air(r, h, m);
  // Down to where the line is lowest, and up again.
  float low = r * sqrt(max(0.0, 1.0 - m * m));
  return 2.0 * exp(-(up - (r - low)) / h) * sqrt(PI * 0.5 * low / h) - exp(-up / h) * Air(r, h, -m);
}

float3 Turned(float3 p, float2 t) {
  return float3(p.x * t.x + p.z * t.y, p.y, p.z * t.x - p.x * t.y);
}

// Sunlight that comes to a place whose up makes this cosine with the Sun:
// through the haze, longer and redder as it sets.
float3 Sunlit(float cosine) {
  float lifted = max(cosine + 0.03, 0.0);
  float through = Air(1.0, _Heights.y, lifted);
  float3 left = exp(-_Haze.rgb * (through * 0.55));
  // The air above a place whose Sun has set is lit still.
  return left * smoothstep(-0.16, 0.14, cosine);
}

// How much of the Sun no moon hides from p.
float Unshaded(float3 p) {
  float open = 1.0;
  for (int i = 0; i < MOONS; i++) {
    float3 off = _Moon[i].xyz - p;
    float along = dot(off, _Sun.xyz);
    float blur = max(along * _SunWide, 1e-4), aside = length(off - _Sun.xyz * along), size = _Moon[i].w;
    if (size > 0.0 && along > 0.0) open *= smoothstep(size - blur, size + blur, aside);
  }
  return open;
}

struct Clouds {
  float tone;
  float warm;
  float height;
  float rough;
  // Toward the Sun, how much higher the clouds are: their shaded sides.
  float relief;
  float wisp;
  float shade;
  // Close by: how much light comes down to it between the billows.
  float open;
};

// The tile about one jet: where, and how that changes from pixel to pixel.
struct Tile { float2 at; float2 dx; float2 dy; };
Tile Lay(float3 p, float3 dx, float3 dy, float lat, float4 jet, float2 turn, float2 around, float2 along) {
  Tile t;
  if (abs(jet.x) > 1.5) {
    // A polar cap: flat over the pole.
    float3 q = Turned(p, turn), qx = Turned(dx, turn), qy = Turned(dy, turn);
    t.at = q.xz * TILE_A; t.dx = qx.xz * TILE_A; t.dy = qy.xz * TILE_A;
  } else {
    float n = jet.z / (2.0 * PI);
    t.at = float2((atan2(p.z, p.x) - jet.y) * n, lat * TILE_A + jet.w);
    t.dx = float2(around.x * n, along.x * TILE_A);
    t.dy = float2(around.y * n, along.y * TILE_A);
  }
  return t;
}

// The level of a cube to look at for a width there. Worked out here and not left
// to the sampler: with anisotropy, across the edge of two faces, one takes the
// next face's place for a long way off and the whole edge is a level or more
// too coarse (one on an NVIDIA card, eight in Mesa's software). So the cubes
// have no anisotropy either: two looks along the longer way stand in for it.
float Level(float3 q, float wide, float side) {
  float3 a = abs(q);
  return log2(max(wide * 0.5 * side / max(a.x, max(a.y, a.z)), 1e-6));
}
float4 Base(float3 q, float3 aside, float wide) {
  float l = Level(q, wide, BASE_SIDE);
  return 0.5 * (texCUBElod(_Base, float4(q - aside, l)) + texCUBElod(_Base, float4(q + aside, l)));
}

// A way along the planet's face, as the tile about a jet has it.
float2 InTile(float3 v, float4 jet, float2 turn, float3 east, float3 north) {
  if (abs(jet.x) > 1.5) return Turned(v, turn).xz;
  return float2(dot(v, east), dot(v, north));
}

float Billow(float2 at, float level) {
  return clamp(0.53 + 1.6 * (tex2Dlod(_Detail, float4(at, 0.0, level)).a - 0.5), 0.0, 1.0);
}

float3 Detail(Tile t, float size, float2 aside) {
  return tex2Dgrad(_Detail, t.at * size + aside, t.dx * size, t.dy * size).rgb - 0.5;
}

// The clouds at p, seen along `look`, whose neighbours on the screen are dx and
// dy away. `near`: 0 where only the cubes are to be seen. `deep`: from 0 to 1,
// for an eye close over them, billows with room between.
// `above`: how far the eye is over the thin cloud, 0 beneath it.
Clouds CloudsAt(float3 p, float3 dx, float3 dy, float3 look, float near, float deep, float above) {
  Clouds c;
  float lat = asin(clamp(p.y, -1.0, 1.0));
  int i = 0;
  for (int k = 1; k < JETS - 1; k++) if (lat >= _Jet[k].x) i = k;
  float4 a = _Jet[i], b = _Jet[i + 1];
  float2 ta = _Turn[i].xy, tb = _Turn[i + 1].xy;
  float go = clamp((lat - a.x) / (b.x - a.x), 0.0, 1.0);
  float lx = length(dx), ly = length(dy);
  float3 longer = dx;
  if (ly > lx) longer = dy;
  float wide = max(min(lx, ly), max(lx, ly) * 0.5);
  float4 of = Base(Turned(p, ta), Turned(longer, ta) * 0.25, wide);
  float4 to = Base(Turned(p, tb), Turned(longer, tb) * 0.25, wide);
  // Of the two the higher cloud is seen first, so neither fades through the
  // other.
  float w = smoothstep(0.22, 0.78, go + (to.g - of.g) * 0.9 * (1.0 - abs(2.0 * go - 1.0)));
  float4 s = lerp(of, to, w);

  int j = 0;
  for (int m = 0; m < STRIPS - 1; m++) if (lat >= _Strip[m].x) j = m + 1;
  float2 ts = _Strip[j].yz;
  float3 inStrip = Turned(p, ts);
  float4 storm = texCUBElod(_Storms, float4(inStrip, Level(inStrip, max(wide, 0.7 * max(lx, ly)), STORM_SIDE)));
  c.tone = lerp(s.a, storm.g, storm.a);
  c.warm = lerp(s.r, storm.r, storm.a);
  c.height = lerp(s.g, storm.b, storm.a) - 0.5;
  c.rough = s.b;
  c.relief = 0.0;
  c.wisp = 0.0;
  c.shade = 0.0;
  c.open = 1.0;
  if (near <= 0.0) return c;

  float across = max(p.x * p.x + p.z * p.z, 1e-6), level = sqrt(across);
  float2 around = float2(p.x * dx.z - p.z * dx.x, p.x * dy.z - p.z * dy.x) / across;
  float2 along = float2(dx.y, dy.y) / level;
  float3 east = float3(-p.z, 0.0, p.x) / level, north = cross(p, east) * -1.0;
  float up = max(dot(p, _Sun.xyz), 0.0);
  float2 sun = float2(dot(_Sun.xyz, east), dot(_Sun.xyz, north));
  float2 slant = -float2(dot(look, east), dot(look, north)) / max(-dot(look, p), 0.12);

  // The tile lies about the nearer jet, sharply taken over by the other, as
  // the cubes' own clouds are.
  Tile la = Lay(p, dx, dy, lat, a, ta, around, along), lb = Lay(p, dx, dy, lat, b, tb, around, along);
  // Bent by the clouds it lies on, and leaning as high ones do.
  float2 bend = float2(c.warm - 0.5, c.height) * 0.10 + slant * (c.height * 0.0016 * TILE_A);
  // Where one has it all the other is not looked at.
  float3 f = float3(0.0, 0.0, 0.0), g = f;
  // A little way toward the Sun, longer shadows as it sinks.
  float2 step_ = sun * (0.0011 * TILE_A / max(up, 0.25));
  if (w < 1.0) f += Detail(la, 1.0, bend) * (1.0 - w);
  if (w > 0.0) f += Detail(lb, 1.0, bend) * w;
  g = f;
  if (deep < 1.0) {
    g = f * deep;
    if (w < 1.0) g += Detail(la, 1.0, bend + step_) * (1.0 - w) * (1.0 - deep);
    if (w > 0.0) g += Detail(lb, 1.0, bend + step_) * w * (1.0 - deep);
  }
  // Billows where it is rough, and toward a pole, where the tile lies flat and
  // its streaks would run across the wind.
  float billows = max(smoothstep(0.35, 0.85, c.rough), smoothstep(0.955, 0.985, abs(p.y)));
  float fine = lerp(f.x, f.y * 1.2, billows);
  float beside = lerp(g.x, g.y * 1.2, billows);
  c.relief = beside - fine;

  // Small clouds, and thin ones high over all.
  Tile at = la;
  float4 jet = a;
  float2 turned = ta;
  if (w > 0.5) { at = lb; jet = b; turned = tb; }
  float2 lean = slant * (fine * 0.0010 * TILE_B);
  if (deep > 0.0) {
    // Down between the billows along the line of sight, to the first it meets.
    float2 from = at.at * (TILE_B / TILE_A) + bend * 3.0;
    float level = log2(max(sqrt(length(at.dx) * length(at.dy)) * (TILE_B / TILE_A) * TILE_SIDE, 1.0));
    // Rounded: what is smaller than a couple of hundred metres is no wall of cloud.
    // And by the longer way across a pixel, or far edges shimmer as one moves.
    float longest = log2(max(max(length(at.dx), length(at.dy)) * (TILE_B / TILE_A) * TILE_SIDE, 1.0));
    float puffs = max(lerp(level, longest, 0.75) + 0.4, 2.2);
    // None where two jets' tiles meet, and none too small to be seen.
    float much = deep * smoothstep(0.0, 0.5, abs(2.0 * w - 1.0)) * (1.0 - smoothstep(3.5, 6.5, level));
    if (much > 0.0) {
      float2 onward = InTile(look - p * dot(look, p), jet, turned, east, north) * (DEEP * TILE_B * much / max(-dot(look, p), 0.30));
      float2 sunward = InTile(_Sun.xyz - p * dot(_Sun.xyz, p), jet, turned, east, north) * (DEEP * TILE_B * much / max(up, 0.22));
      // Gathered, not stopped at the first: a cloud's edge is soft.
      float through = 1.0, gone = 0.0, stands = 0.0;
      for (int n = 1; n <= STEPS; n++) {
        float down = (float(n) - 0.5) / float(STEPS);
        float thick = through * clamp((Billow(from + onward * down, puffs) - 1.0 + down) * 3.5 + 0.12, 0.0, 1.0);
        gone += thick * down;
        through -= thick;
      }
      gone += through;
      stands = 1.0 - gone;
      lean = onward * gone;
      // Which way its side faces, and what stands between it and the Sun.
      float2 here = from + lean;
      float side = Billow(here + sunward * 0.16, puffs) - Billow(here, puffs);
      float block = Billow(here + sunward * 0.6 * gone, puffs) - stands - 0.6 * gone;
      c.open = clamp(1.0 - 3.0 * side, 0.45, 1.7) * (1.0 - 0.5 * smoothstep(0.0, 0.30, block)) * lerp(0.36, 1.58, smoothstep(0.08, 0.92, stands));
      c.open = lerp(1.0, c.open, much);
      // The smallest, on the billows' sides, while they are to be seen.
      float finest = 1.0 - smoothstep(0.8, 2.0, level);
      if (finest > 0.0) {
        Tile small_ = at;
        small_.at += lean * (TILE_A / TILE_B);
        c.open *= 1.0 + 0.35 * Detail(small_, TILE_C / TILE_A, bend).y * much * finest;
      }
    }
  }
  float3 small = Detail(at, TILE_B / TILE_A, lean + bend * 3.0);
  float3 next = small;
  // Their shaded sides, where the billows have none.
  if (deep < 1.0) next = lerp(Detail(at, TILE_B / TILE_A, lean + bend * 3.0 + sun * (0.00011 * TILE_B / max(up, 0.25))), small, deep);
  float knots = max(0.15 + 0.55 * c.rough, smoothstep(0.955, 0.985, abs(p.y))), tiny = lerp(small.x, small.y, knots), tinier = lerp(next.x, next.y, knots);
  float2 high = slant * (_Heights.w * TILE_A * 0.71);
  float2 thrown = sun * (_Heights.w * TILE_A * 0.71 / max(up, 0.2));
  if (above > 0.0) {
    c.wisp = Detail(at, 0.71, high).z * above;
    c.shade = Detail(at, 0.71, thrown).z * above;
  }

  float few = near * near;
  c.height += (fine * 0.85 + tiny * 0.45 * few) * near;
  c.tone += (fine * 0.34 + tiny * 0.12) * near;
  c.relief = (c.relief + (tinier - tiny) * 0.6 * few) * near;
  c.open = lerp(1.0, c.open, near);
  c.wisp *= few * few;
  c.shade *= few * few;
  return c;
}

float3 Paint(Clouds c) {
  float t = clamp(c.tone, 0.0, 1.0);
  float3 low = lerp(_Dark.rgb, _Middle.rgb, smoothstep(0.0, 0.52, t));
  float3 paint = lerp(low, _Light.rgb, smoothstep(0.42, 1.0, t));
  paint *= 1.0 + (c.warm - 0.5) * _Warm.rgb;
  return paint * max(1.0 + c.height * 0.62, 0.15);
}

// The mist at the deck's top: from an eye in it, whose up makes this cosine with
// the Sun, along a line of slope m.
float3 Mist(float cosine, float m) {
  return lerp(_Middle.rgb, _Light.rgb, 0.45) * Sunlit(cosine) * (0.30 + 0.55 * max(cosine, 0.0)) * lerp(0.75, 1.0, smoothstep(-0.3, 0.6, m));
}

// Whether a line of sight ends in cloud; else it goes on through the haze.
bool Decked(float3 eye, float3 look) {
  float deck = 1.0 + _Heights.x, r = length(eye), high = r - deck, b = dot(look, eye);
  return high < 0.0 || (b < 0.0 && b * b > high * (r + deck));
}

// What is seen from `eye` along `look`: colour, linear, and how much of what is
// behind it hides. dx, dy: how `look` changes from pixel to pixel.
float4 GasGiant(float3 eye, float3 look, float3 lookX, float3 lookY) {
  float deck = 1.0 + _Heights.x;
  float r = length(eye);
  float3 over = eye / r;
  float high = r - deck;
  float m = dot(look, over);
  // Along the line to the deck: (r + ...)^2 kept small for one close by.
  float b = r * m;
  float inside = b * b - high * (r + deck);
  float3 sun = _Sun.xyz;

  if (high < 0.0) {
    // Under the deck: a ceiling above, gloom beneath, and a darker deck at the
    // planet's own level, all in fog.
    float deep = -high;
    float far = -b + sqrt(max(inside, 0.0));
    float floor_ = b * b - (r - 1.0) * (r + 1.0);
    bool down = m < 0.0 && floor_ > 0.0;
    if (down) far = -b - sqrt(floor_);
    float3 hit = normalize(eye + look * far);
    float cosine = dot(over, sun);
    float3 light = Sunlit(cosine) * smoothstep(-0.10, 0.45, cosine) * _Sun.w;
    float gloom = exp(-deep / 0.0042);
    float3 murk = lerp(_Middle.rgb, _Dark.rgb, 1.0 - gloom) * (0.75 + 0.12 * _Warm.rgb);
    float3 fog = murk * light * (0.09 + 0.55 * gloom) * (0.62 + 0.38 * m);
    // Out of the mist, on the way down, with no step.
    fog = lerp(fog, Mist(cosine, m) * _Sun.w, exp(-deep / 0.0010));
    float slope = max(abs(dot(look, hit)), 0.02);
    float3 dx = (lookX - look * dot(look, lookX)) * far, dy = (lookY - look * dot(look, lookY)) * far;
    dx -= look * (dot(dx, hit) / dot(look, hit)); dy -= look * (dot(dy, hit) / dot(look, hit));
    Clouds c = CloudsAt(hit, dx, dy, look, 1.0, 0.0, 1.0);
    float3 seen = fog * (1.0 + (down ? 1.4 : 2.2) * c.height + (down ? 0.0 : 0.5) * (c.tone - 0.5));
    float clear = exp(-far / 0.0060) * (1.0 - exp(-deep / 0.0006));
    return float4(lerp(fog, seen, clear), 1.0);
  }

  float hazeH = _Heights.y, mistH = _Heights.z;
  bool hits = m < 0.0 && inside > 0.0;
  // The haze along the line, and the part of it before any mist.
  float3 thick, before;
  float mist;
  float cosine;
  float3 colour = float3(0.0, 0.0, 0.0);
  float close = 1.0 - smoothstep(0.004, 0.02, high);
  float3 at;
  if (hits) {
    float far = -b - sqrt(inside);
    float3 p = (eye + look * far) / deck;
    p = normalize(p);
    float out_ = max(-dot(look, p), 0.0);
    // From here back to the eye, and no farther.
    float3 air = _Haze.rgb * max(Air(deck, hazeH, out_) - exp(-high / hazeH) * Air(r, hazeH, max(-m, 0.0)), 0.0);
    thick = air;
    before = air;
    mist = _Haze.w * max(Air(deck, mistH, out_) - exp(-high / mistH) * Air(r, mistH, max(-m, 0.0)), 0.0) * close + 7.0 * exp(-high / 0.00014);
    // Neighbours on the deck, by the plane that touches it.
    float slope = max(out_, 0.015);
    float3 dx = (lookX - look * dot(look, lookX)) * far, dy = (lookY - look * dot(look, lookY)) * far;
    dx += look * (dot(dx, p) / slope); dy += look * (dot(dy, p) / slope);
    // A texel of the cubes is 0.00077 wide.
    float wide = max(length(dx), length(dy));
    float near = 1.0 - smoothstep(0.0005, 0.0020, min(length(dx), length(dy)));
    near *= 1.0 - smoothstep(0.02, 0.10, wide);
    Clouds c = CloudsAt(p, dx / deck, dy / deck, look, near, 1.0 - smoothstep(0.0045, 0.012, high), smoothstep(_Heights.w, _Heights.w * 2.4, high));
    cosine = dot(p, sun);
    float day = max(cosine, 0.0), open = Unshaded(p);
    // Cloud is no matt ball: flatter in the middle, darker to the limb.
    float lit = pow(day + 0.004, 0.96) * 1.04 * pow(out_ + 0.03, 0.10) * open;
    lit *= clamp(1.0 - c.relief * (1.7 + 0.3 * (1.0 - day)), 0.30, 1.8);
    lit *= 1.0 - 0.42 * smoothstep(0.05, 0.42, c.shade);
    lit *= c.open;
    colour = Paint(c);
    float veil = 0.30 * smoothstep(0.06, 0.40, c.wisp);
    colour = lerp(colour * lit, _Light.rgb * 1.05 * pow(day + 0.004, 0.8) * open, veil);
    // Light from the sky about, and what seeps round the edge of the night.
    float3 dusk = Sunlit(cosine);
    colour = colour * dusk + Paint(c) * _Glow.rgb * 0.10 * smoothstep(-0.20, 0.25, cosine);
    at = p;
  } else {
    float up = Along(high, r, hazeH, m);
    thick = _Haze.rgb * up;
    mist = _Haze.w * Along(high, r, mistH, m) * close + 7.0 * exp(-high / 0.00014);
    // Mist is met where the line is lowest, at the eye if it only climbs.
    before = float3(0.0, 0.0, 0.0);
    if (m < 0.0) {
      float low = r * sqrt(max(0.0, 1.0 - m * m));
      before = max(thick - _Haze.rgb * exp(-(low - deck) / hazeH) * Air(low, hazeH, 0.0), 0.0);
    }
    // Where the line is lowest, or the eye itself.
    at = m < 0.0 ? normalize(eye - look * b) : over;
    cosine = dot(at, sun);
  }
  mist = min(mist, 40.0);
  thick = min(thick, float3(40.0, 40.0, 40.0));
  float3 left = exp(-thick);
  // The haze's light: brighter toward the Sun, and long after it has set.
  float toward = dot(look, sun);
  // Inside it more so: a bright horizon, and brightest under the Sun.
  float among = exp(-high / 0.0055) * (1.0 - exp(-high / 0.0012)), ahead = max(toward, 0.0);
  float phase = 0.80 + 0.20 * toward * toward + 0.55 * pow(ahead, 24.0) + among * (0.75 + 1.3 * ahead * ahead * ahead);
  float3 lamp = Sunlit(cosine) * lerp(0.30, 1.0, smoothstep(-0.05, 0.6, cosine));
  float white = exp(-mist);
  float3 mistColour = Mist(dot(over, sun), m) * (1.0 + 0.9 * among);
  // The mist lies on the deck, under the haze, but for an eye that is in it.
  float3 glow = _Glow.rgb * lamp * phase * (1.0 - left);
  float3 leftOver = exp(-min(before, float3(40.0, 40.0, 40.0)));
  float3 under = lerp(mistColour * leftOver + _Glow.rgb * lamp * phase * (1.0 - leftOver), colour * left + glow, white), within = lerp(mistColour, colour * left + glow, white);
  colour = lerp(under, within, exp(-high / mistH));
  float cover = hits ? 1.0 : 1.0 - white * left.g;
  return float4(colour * _Sun.w, cover);
}

// As the screen wants it, with a grain too fine to see in place of steps.
float4 Shown(float4 c, float2 pixel) {
  float3 g = pow(max(c.rgb, float3(0.0, 0.0, 0.0)), float3(0.4545, 0.4545, 0.4545));
  float grain = frac(52.9829189 * frac(dot(floor(pixel), float2(0.06711056, 0.00583715))));
  return float4(g + (grain - 0.5) / 255.0, c.a);
}
