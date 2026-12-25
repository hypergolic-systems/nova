# KSP on the bench Mac

One command from this box starts a KSP install on the Mac mini
(`$MAC_BENCH_HOST`, as ssh takes it: `user@address`; i3-8100B, UHD 630, no monitor), brings it to places,
records every frame's time and a picture of each view, and quits it.

```
tools/mac-bench/bench.py run stock --out tmp/mini/stock                                    # stock's ground, 8 places, twice: ~25 min
tools/mac-bench/bench.py run stock --out tmp/mini/try --places tools/mac-bench/places/pad.txt --repeat 1 --seconds 5    # ~3 min
tools/mac-bench/refresh-nova.sh main                                                       # ~/ksp-bench/nova, from what is committed there
tools/mac-bench/bench.py run nova --out tmp/mini/nova --places tools/mac-bench/places/nova.txt      # ~40 min
tools/mac-bench/bench.py state                                                             # what runs there now
```

Out come `<install>.txt` (the table, and how far the passes are apart),
`<install>.json` (everything, each frame included) and
`<install>-<place>-<height>.png`.

## What is measured

- The clock is paused, KSP's UI hidden, a small vessel stands 40 m behind the
  camera, the Sun is 35 degrees up. No physics runs, so a frame is what
  drawing costs. In play each frame costs more.
- `mean`: the machine's pace, the figure to compare. Where the processor
  waits for the GPU, frames come in turns (3 ms, 38 ms, ...), so the median
  can mislead.
- `median`, `95 %`, `99 %`, `worst`: from one `Update` to the next, no vsync, no frame cap.
- `main`: processor time of the main thread a frame; `all CPU`: of all threads. A driver that waits by spinning counts as busy.
- `GPU %`: how busy macOS says the GPU is, just after the record. KSP has OpenGL here and Unity has no GPU timer for it.
- `small`: the mean in a 400 x 225 window: about what the processor alone needs. `limit` is `GPU` where that is under 80 % of the full window's.
- What else used the processor before each view is in the JSON, and in the table when it is over 40 % of a core.

The settings are in `mac.py` (`SETTINGS`, terrain detail High) and are
written to the install before every start: 1600 x 900 window, terrain shaders
3, full textures, 2x anti-aliasing, no scatter. `--window 1280x720` changes the size.

`--running` leaves the clock running, so that a frame has physics in it too.

`--motion` adds two flights at each place on the ground (`MOTIONS` in
`bench.py`), with the camera moved by the wall clock: `down` from 5 km to 20 m
at 160 m/s, and `pass`, 100 m over the ground at 250 m/s. There `99 %` and
`worst` are what to look at. It adds 1.5 minutes a place and pass.

`--without globe_air` measures each view twice, the second time (`<place>-off`)
with the air before the globe left out, and writes the difference. By hand, in
the running game: `bench.py cmd nova nova op=globe_air on=false`.

Hidden ground: `bench.py cmd nova nova op=planet_hidden drawn=true` draws
the patches behind nearer ground as well: the picture must stay the same.

Places: `places/*.txt`, a line each: name, body, latitude, longitude,
heading, pitch, heights above ground (or `orbit:<altitude>`).

By hand: `bench.py start stock`, `bench.py cmd stock help`, `bench.py cmd stock bench_view`, `bench.py stop stock`.

## On the Mac

- `~/ksp` is the owner's: only read. Everything here is in `~/ksp-bench`:
  `stock` and `nova` (links into `installs.noindex/`, which Spotlight leaves
  alone), `logs/`, `pictures/`.
- `install-stock.sh` makes `stock` again; `install-stock.sh driver` only renews the test driver, after a change to `plugins/Nova.TestDriver`.
- One KSP at a time. A run stops the KSP it started, by its pid, also when it fails or is interrupted.
- `caffeinate` keeps the display awake while that KSP lives.
- The server of a Nova install runs on the Mac, started by the mod, as a player's does. Its data is in `~/ksp-bench/nova/NovaData`.

Clean up: `ssh "$MAC_BENCH_HOST" 'rm -rf ~/ksp-bench'`, and here
`git worktree remove --force .worktrees/terrain-mini-src`. KSP also leaves
`~/Library/Preferences/unity.Squad.Kerbal Space Program.plist` (window size).
