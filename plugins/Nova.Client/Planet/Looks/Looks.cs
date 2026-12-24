namespace Nova.Client.Planet {

  // How the planets look: a file each (PlanetLook.cs says what is in one),
  // and this list of them.
  public static partial class Looks {
    // In any order: branches that each add lines here merge by keeping both
    // (.gitattributes).
    public static readonly PlanetLook[] All = {
      Kerbin(),
      Mun(),
      Duna(),
      Moho(),
      Ike(),
      Dres(),
      Minmus(),
      Gilly(),
      Bop(),
      Pol(),
      Vall(),
      Tylo(),
      Eeloo(),
      Eve(),
      Laythe(),
    };

    // Null for a planet nobody has given one.
    public static PlanetLook Of(string planet) => System.Array.Find(All, l => l.Planet == planet);
  }
}
