---
name: ksp-reference
description: Where to read stock KSP 1.12.5's source (decompiled C#) and its stock data. Use whenever a task needs to know how stock KSP does something — a class, method, private field, event, scene transition or save/craft format — before writing a Harmony patch, a transpiler, reflection against a private member, or any code in plugins/ that calls into Assembly-CSharp; or when asked "how does stock do X", "where is X in KSP", or "what does stock call when X".
---

# Stock KSP source

Decompiled KSP 1.12.5 (build 03190, Linux) lives at **`~/dev/ksp-src/`**. Read it freely; never modify it. KSP 1.x will never be patched again, so private members, transpilers and reflection are safe targets.

| Directory | Assembly | What is in it |
|---|---|---|
| `~/dev/ksp-src/Assembly-CSharp/` | `Assembly-CSharp.dll` | Almost everything: `Vessel`, `Part`, `PartModule`, `FlightGlobals`, `HighLogic`, `GameEvents`, `ShipConstruction`, `EditorLogic`, `Orbit`, `CelestialBody`, `ProtoVessel`, `ConfigNode`, the stock modules (`Module*.cs`) |
| `~/dev/ksp-src/Assembly-CSharp-firstpass/` | `Assembly-CSharp-firstpass.dll` | Vectrosity, Steamworks, Lingoona |
| `~/dev/ksp-src/KSPAssets/` | `KSPAssets.dll` | Asset bundle loading, KSPedia |

Layout (ILSpy project output, `ilspycmd -p`): types in the global namespace are files directly under the assembly's directory (`Assembly-CSharp/Vessel.cs`); namespaced types are under a directory named after the full namespace (`Assembly-CSharp/KSP.UI.Screens/StageManager.cs`, `Assembly-CSharp/Expansions.Serenity/`, `Assembly-CSharp/ModuleWheels/`, `Assembly-CSharp/CommNet/`). Nested types are inside their outer type's file.

## Finding things

```
rg -n "class FlightLogger\b" ~/dev/ksp-src            # a type
rg -n "void AttemptVesselSwitch" ~/dev/ksp-src        # a method
rg -n "onVesselCreate\b" ~/dev/ksp-src/Assembly-CSharp # who fires / listens to an event
rg -ln "ShipConstruction\.backups" ~/dev/ksp-src       # who uses a member
```

Prefer grepping the whole tree over guessing a file name: many types share a file with others, and compiler-generated names (`<Method>d__12`, `<>c__DisplayClass`) mark coroutines and lambdas, which a transpiler must target by those names.

## Other stock references

- The game install: `~/games/KSP` (also `./game` in the Nova repo). Managed DLLs are in `KSP_Data/Managed/`; stock part configs in `GameData/Squad/Parts` and `GameData/SquadExpansion`.
- A modded install for reading ReStock Plus: `~/games/KSP-restock` (never mod `~/games/KSP`).
- Unity 2019.4 engine types (`UnityEngine.*`) are not decompiled here; read `KSP_Data/Managed/UnityEngine.*.dll` with ilspycmd if needed.

## Regenerating

Only if the install's DLLs change (they should not):

```
export PATH=$PATH:~/.dotnet/tools
M=~/games/KSP/KSP_Data/Managed
cd ~/dev/ksp-src && for a in Assembly-CSharp Assembly-CSharp-firstpass KSPAssets; do
  ilspycmd -p -o $a -r $M $M/$a.dll; done
```

ilspycmd 9.1 reproduces the existing tree exactly (only the `.csproj` files differ).

## When citing

Cite stock code as `~/dev/ksp-src/Assembly-CSharp/<File>.cs:<line>`, and record the stock fact a Nova patch depends on in a comment where it is handled (see CLAUDE.md, "Stock facts").
