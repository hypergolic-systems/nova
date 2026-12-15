# Vessels

What a vessel is, how vessels come into being and end, and which vessel the player flies. How rules are written and kept: [`README.md`](README.md). A vessel separated by staging a decoupler is in [`staging.md`](staging.md) (STAGE-9 to STAGE-14).

## 1. Break-up

**VES-1.** A vessel that physics breaks apart (a collision, a joint failing) becomes the pieces it broke into, each a vessel of its own, as they actually came apart; nothing is worked out about which piece is which. If the vessel being flown ends in a break-up, the game chooses what the player flies next: a piece of that break-up that can be controlled (the most massive); otherwise the nearest controllable, stable vessel; otherwise the flight ends at the tracking station. Wreckage that cannot be controlled is never flown. A piece of "that break-up" is one split off in the 2 s before the vessel ended.
