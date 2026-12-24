namespace Nova.Client.Planet {

  // The layers of the ground's textures, in the order they lie in the arrays:
  // this list is the one place that says it, and
  // tools/terrain-shaders/make_textures.py reads it from here. So a name, one
  // to a line, a comma after it, and no numbers: nobody may count on one but
  // the shader, which knows the first fourteen by theirs. New ones go to the end; branches that each
  // add some merge by keeping both (.gitattributes), and the textures are made
  // again. How to make one: server/nova-terrain/ADDING_A_PLANET.md.
  public enum GroundLayer {
    Grass,
    Forest,
    Steppe,
    Sand,
    Rock,
    Snow,
    Beach,
    Volcanic,
    Regolith,
    Mare,
    RedDust,
    // The first three as seen from tens of metres and farther, which the
    // shader takes by itself.
    Meadow,
    Canopy,
    Scrub,
  }
}
