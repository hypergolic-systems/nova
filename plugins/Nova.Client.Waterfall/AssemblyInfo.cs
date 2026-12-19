// KSP loads GameData's folders in name order, so GameData/Nova comes before
// GameData/Waterfall; declaring the dependency has KSP load Waterfall first.
[assembly: KSPAssemblyDependency("Waterfall", 0, 0)]
