# Nova on the laptop, served from the dev box

Date: 2026-12-15. Status: approved 2026-12-15.

## Intent

The owner wants to play Nova from the latest sources on their laptop (a Mac with its own development copy of KSP, and Dragonglass), with a debugging loop tight enough to iterate on the editor (the parts browser, load and save) and everything after it. Two things make the loop tight:

1. Claude, working on the dev box, sees what the server persisted and logged while the owner plays: its data directory, saves, craft files and log, and KSP's own log.
2. A change that does not touch the KSP plugin is tested without restarting KSP, which takes minutes. The server restarts; the running game carries on.

This document covers getting Nova running on the laptop against a server on the dev box. Carrying on after a server restart without leaving the scene (resume from a checkpoint, and autosave) is a second piece of work with its own design; until it lands, a server restart sends KSP back to its offline state as today (see "What this does not do").

## Goals

- KSP on the laptop runs `Nova.Client` and Nova's UI, both built on the dev box from the working tree, and connects to `nova-server` running on the dev box.
- One command on the dev box builds what the laptop needs and puts it where the laptop's KSP loads it. No build step on the Mac.
- The server on the dev box reads part definitions straight from the repository's `data/`, so a definition edit is live after a server restart.
- The server's data directory and log, and KSP's log, are readable on the dev box while the owner plays.
- Nova's UI runs in KSP with `Nova.Client`: Dragonglass routes the main menu, editor and flight scenes to Nova's UI, and the UI finds the server.

## Non-goals

- Resuming the scene after a server restart, offline handling, autosave. Separate design (`resume and autosave`), next.
- Running the server on the Mac, or a macOS build of the server. A player's install still starts its own server (unchanged); only the laptop's development setup attaches to a remote one.
- Making every UI view work against the new server. Flight's vessel view is still fed by the old mod's topics (`legacy` adapter), which `Nova.Client` does not publish, so it will be largely empty in flight. That is known and out of scope; the editor's views are on the server's topics and are the target.
- A general "remote server" feature for players.

## Anti-goals

- Anything that changes how a player's install starts and talks to its server, beyond a new opt-in attach mode.
- Exposing the server beyond the tailnet. It listens on the dev box's tailnet address, never on every interface, and requires a token.
- A second copy of the part definitions to keep in step (the server reads `data/` in the repo, not a synced copy).

## Constraints and facts

- Round trip dev box ↔ laptop is about 70 ms (`tailscale ping alex-m4`, direct path over the site-to-site LAN). The per-frame exchange never waits for an answer (`plugins/Nova.Client/FrameExchange.cs`), so KSP does not stall, but every server answer reaches KSP 3 to 4 physics frames late (a `Separate` after staging, `SetOrbit` after warp, `Reconcile`, topic frames). A local server answers within a frame. Lag is a condition the design claims to handle; this setup is the first to exercise it, so latency bugs may appear, and the first question about an oddity is whether it also happens with a local server.
- Mutagen (`~/dev/workspace/laptop.md`) mirrors `/home/alx/dev` two-way to `~/devbox` on the Mac, within a second or two, ignoring `.git`, `target/`, `node_modules/` and a few others. Mode `two-way-safe`: conflicts are held, never overwritten.
- `nova-server` binds 127.0.0.1 only and, when started by the plugin, announces its ports and a random token on stdout and exits when the plugin's pipe closes (`server/nova-server/src/main.rs`). `--dev` gives fixed ports (control 47600, topics 47601), no token or Origin checks, accepts development commands, and never exits on a parent's death. `--announce-file` writes the announcement to a file.
- The plugin today always starts its own server (`ServerProcess`, `NovaClient.cs`): a server it did not start cannot be used. The topic channel's URL and token reach the UI through `UiHandoff` (`plugins/Nova.Client/UiHandoff.cs`), which nothing republishes: the UI's `NovaServer` topic (`ui/apps/nova/src/server/connect.ts`) has no publisher. Scene routing to Nova's UI (`SceneMapTopic.SetOverride`) is done only by the old mod (`legacy/Nova/NovaUiOverrideAddon.cs`). `just client-install` installs no UI bundle. So Nova's UI has never run in KSP with `Nova.Client`.
- The old mod and `Nova.Client` must never be installed together (`client-install` refuses). The laptop's development KSP (`game-laptop`) starts from stock and has never held the old mod.
- `Nova.Client.Dragonglass` is built only where `$DRAGONGLASS_PATH` is set; it is on the dev box (`~/dev/dragonglass`). The laptop's Dragonglass is built natively on the Mac (its CEF sidecar and native plugin cannot be built on Linux), from the mirrored checkout (`~/devbox/dragonglass`), so that the dev box's checkout and the laptop's install are the same version, as they must be for the `Nova.Client.Dragonglass` DLL to load against it.
- KSP is an Intel-only binary: the Mac needs Rosetta 2. Apple is ending Rosetta, so the laptop must not be moved to a macOS release without it.

## Approaches considered

1. **Server on the laptop** (a macOS build), its data directory synced back by Mutagen. No lag. Needs the Rust toolchain, cmake and HiGHS built on the Mac or a cross-compile from Linux (painful for HiGHS); Claude sees only synced copies of the server's state, a second or two late.
2. **Server on the dev box, KSP on the laptop connects to it over Tailscale.** Chosen. No Mac toolchain; Claude rebuilds and restarts the server in place and reads its state first-hand. Costs about 70 ms of lag on every server answer. The server listens on the dev box's tailnet address only and requires a token (the tailnet also holds tagged devices).
3. **The same through an SSH tunnel** (the server keeps binding loopback). Rejected by the owner: one more thing to keep up on the Mac, for nothing the token does not already give.

## Design

### The laptop's GameData lives on the dev box

The laptop has a KSP of its own for this, at `~/devbox/nova/game-laptop` on the Mac: a full copy of the Steam install (1.12.5, both expansions), run directly from its `KSP.app`. Steam's own copy is never modded. Of that directory only `GameData` syncs, as a real directory, to `~/dev/nova/game-laptop/GameData` on the dev box (gitignored, beside `game`); the rest is ignored by the Mutagen session (`/nova/game-laptop/*`, then `!/nova/game-laptop/GameData`). So the dev box has the laptop's exact install: the server reads part titles from it, what mods are installed is visible here, and Nova is installed into it directly. It syncs both ways: what is deleted there on the dev box is deleted from the laptop's game. Stock's `GameData` with the expansions is 2.0 GB; the dev box has room. ModuleManager's cache (if installed) changes at each boot and syncs back: harmless. Mutagen skips absolute symlinks, so nothing KSP needs inside `GameData` may be one.

### On the dev box: `just laptop`

Builds, from the working tree, everything the laptop's KSP loads, into `~/dev/nova/game-laptop/GameData/Nova/` (the recipe takes the path, defaulting to that):

- `Nova.Client.dll`, `0Harmony.dll`, `0protobuf-net.dll` (as `client-install` names them), `Nova.Client.Dragonglass.dll`.
- `UI/`: the Nova UI bundle (`ui/apps/nova/dist`), as the old `dist` recipe laid it out for Dragonglass's importmap (`@nova/<file>`).
- `Data/`: a copy of `data/`. The server does not read it (it reads the repository's `data/`), but the plugin's install layout expects it; the builder decides whether the attached plugin needs it at all.
- `attach.txt` in `GameData/Nova/` (owner's choice; a `.txt`, not a `.cfg`, which KSP would parse as a ConfigNode): says this install attaches to a server instead of starting one, at the dev box's tailnet address and port 47600, with the server's token.
- No `bin/nova-server`.

The recipe copies file by file and leaves `PluginData/` alone. Mutagen carries each file whole, so the Mac never sees a half-written file; a rebuild while KSP runs takes effect at the next KSP start (the UI bundle at the next page load).

### On the dev box: `just laptop-server`

Runs `nova-server` with fixed ports (control 47600, topics 47601) on the dev box's tailnet address, a fixed token (kept in a gitignored file and written into `attach.cfg` by `just laptop`), and development commands on, with:

- `--definitions data` (the repository's definitions) and `--gamedata ~/dev/nova/game-laptop/GameData` (the laptop's own PART configs, for titles; KSP's own report says which parts exist).
- New server options this needs: an address to listen on (today it is always 127.0.0.1), and the address the server names in `Welcome.topics_url` and its announcement, which must be the tailnet address the Mac can reach. The topic channel's Origin check must admit the page Dragonglass serves Nova's UI from. `--dev` turns the token off, so this recipe does not use `--dev` as it stands; the builder decides whether to split `--dev`'s parts into separate options or add the few it needs.
- `--data-dir nova-data/laptop` (gitignored) so saves, craft files and the log are in the repository, readable by Claude, and kept apart from other development runs.
- Rebuild and restart on change: when server sources or `data/` change, rebuild and restart the server on the same ports. The builder picks the tool (a loop around `cargo build` and a file watcher, `watchexec`, or `cargo watch`; check what is installed). A failed build leaves the last good server running.
- One server per KSP session, as with a player's install (designer's call): when KSP quits cleanly (its `Goodbye`), the server exits and the recipe starts a fresh one; what was not saved is gone. Reason: a `--dev` server outlives its client today and keeps the world, and the core refuses a new client's `ReportInstall` while the world holds vessels (`core.rs` `op_report_install`), so a KSP restart against a used server fails. A connection that drops without `Goodbye` keeps the server running: that case is the resume design's.

### On the Mac (one-time setup, done by the owner, documented in `~/dev/workspace/laptop.md` and the README section below)

- Copy the Steam install to `~/devbox/nova/game-laptop`, leaving out any mods, with the Mutagen ignores above in place first.
- Rosetta 2 (`softwareupdate --install-rosetta`).
- Dragonglass, built from `~/devbox/dragonglass` and installed into `game-laptop`. Build in a copy outside the synced tree: the build writes `obj/`, `out/` and `release/` into the source, which Mutagen would carry to the dev box's checkout. Repeat whenever the dev box's Dragonglass changes.
- Tailscale up on the Mac (no tunnel).

### In the plugin: attach mode

- When `attach.cfg` is present in the mod's directory (or an environment variable names an address, for tests on the dev box), `Nova.Client` does not start a server: it connects to the given control address, with the token given (none for a `--dev` server), and takes the topic URL and token from the server's `Welcome` as it does today.
- Everything after the connection is unchanged.
- If the server is not there at start, the plugin reports it the way it reports a server that failed to start today. Retrying and reconnecting belong to the resume design.

### In `Nova.Client.Dragonglass`: Nova's UI in KSP

- Publish the `NovaServer` topic (`[url, token]`) from `UiHandoff` when the client connects, and an empty URL when it disconnects.
- Register Nova's scene entries with Dragonglass's `SceneMapTopic` (`MAINMENU`, `FLIGHT`, `EDITOR` to `@nova/mainmenu`, `@nova/flight`, `@nova/editor`), as the old mod's `NovaUiOverrideAddon` did. `RND` is the old mod's virtual scene and is not registered.
- `just client-install` installs the UI bundle too, where Dragonglass is, so a local install and the laptop's are the same shape.

### Logs

- The server's log is `nova-data/laptop/nova-server.log` on the dev box.
- KSP's log is streamed to the server (owner's decision, 2026-12-15, after a file copy through Mutagen proved unworkable: Mutagen cannot stage a file that grows many times a second). Always on, for every install, not only attached ones:
  - `Nova.Client` hooks `Application.logMessageReceivedThreaded` from when it loads and queues each message: UT-independent wall time, kind (log, warning, error, assert, exception), text, and the stack trace for errors, asserts and exceptions. Lines logged before the control connection is up are kept, up to a bound (the builder's call; a few thousand lines), and sent once it is; past the bound the oldest are dropped and the first batch sent says how many.
  - A new client-to-server message on the control channel (`KspLog`, a batch of lines) carries the queue, at most once per frame. The control protocol version is bumped.
  - The server writes the lines to `<data dir>/ksp.log`, truncated when the server welcomes a client (one KSP session per file; only the welcomed connection's lines are written). This is IO, so it happens in the network layer (`net.rs`), never in the core: the core does not see `KspLog`, and stays deterministic. A write failure is logged once to the server's own log and the lines are dropped; it never stops the server.
  - The `PluginData/ksp.log` copy (`LogCopy`) is removed.
- KSP's own `KSP.log` is turned off once `Nova.Client` loads: the plugin unhooks stock `KSPLog`'s file writer and closes its file (boot lines before that stay in it). Unity's `Player.log` is the engine's and cannot be turned off from a mod; it is turned off by a launch option (`-logFile /dev/null`), the owner's choice per install, documented in CLAUDE.md with the trade-off: a native crash, or one before the plugin connects, then leaves no log.

### Documentation

- A short "Nova on the laptop" section in `CLAUDE.md` (Build and test) with the two recipes, where the logs are, and the lag caveat.
- The Mac-side setup in `~/dev/workspace/laptop.md`.

## Testing

- The attach mode is exercised on the dev box by the harness: a scenario (or a variant of `nova-launch`) that starts `nova-server --dev` itself and runs KSP with the attach setting, through to a launch. This keeps attach mode working without the laptop.
- `NovaServer` and the scene registration cannot run headless (Dragonglass does not run there). They are checked on the laptop by hand: the editor's craft bar and staging stack appear and show the server's craft.
- The lag: one manual flight on the laptop (launch, stage, warp, revert) with the server's frame-lag statistics (`FrameExchange` `stats`) read from the log afterwards.

## Left to the builder

- Names: the attach file and its format, the environment variable, the watcher.
- Whether the attached install needs `Data/`.
- Whether `just laptop-server` uses a debug or release build (release if the solver is too slow in debug at play speed).
