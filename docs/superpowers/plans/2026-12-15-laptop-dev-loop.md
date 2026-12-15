# Nova on the laptop, served from the dev box: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** KSP on the owner's Mac runs `Nova.Client` and Nova's UI, built on the dev box, against a `nova-server` on the dev box reached over Tailscale.

**Architecture:** The server learns to listen on a given address and to name a reachable one in its handshake. The plugin learns an attach mode (connect to a server it did not start) and, in that mode, copies KSP's log into its own `PluginData`. `Nova.Client.Dragonglass` gives Nova's UI the server's address and registers Nova's scenes. Two `just` recipes build into `game-laptop/GameData` (synced to the Mac by Mutagen) and run the server, restarting it on source changes and after each KSP session.

**Tech Stack:** Rust (clap, tokio), C# .NET Framework 4.8 (KSP, Unity), Dragonglass telemetry topics, bash `just` recipes.

**Spec:** `docs/superpowers/specs/2026-12-15-laptop-dev-loop-design.md`

## Global Constraints

- Server ports for the laptop: control 47600, topics 47601. The dev box's tailnet address is `100.82.72.50` (read it with `tailscale ip -4`, never hard-code it in code; recipes may resolve it).
- The server never listens on every interface: it binds exactly the address it is given, default `127.0.0.1`.
- The laptop server requires a token; it is not `--dev` (which turns the token off).
- One server per KSP session: KSP's `Goodbye` ends the server; a dropped connection does not.
- The laptop's install is `game-laptop/GameData` in the repo (gitignored; `~/devbox/nova/game-laptop/GameData` on the Mac). Nova goes in `game-laptop/GameData/Nova`.
- No `.cfg` file is added under `GameData/Nova` (KSP would parse it as a ConfigNode). The attach setting is `GameData/Nova/attach.txt`; logs go in `GameData/Nova/PluginData/` (KSP does not look into `PluginData`).
- A player's install is unchanged: with no attach setting, the plugin starts its own server exactly as today.
- No C# test project exists; C# behaviour is tested through the KSP harness or by hand on the Mac, as the spec's Testing section says.

## Review Focus

1. The server is not reachable when KSP starts (Tailscale down, recipe not running): the player sees the existing failure dialog naming the address, within seconds, not a hang at the loading screen. Pinned in Task 2 (connect with a timeout; the harness recipe's negative run).
2. A malformed or half-filled attach file: a failure naming the file and what is wrong, never a silent fallback to starting a local server. Pinned in Task 2.
3. A wrong token (the token file regenerated while the Mac holds the old one): the server's refusal reaches the dialog as today. Pinned in Task 4 (the token is created once and reused).
4. The tailnet address is gone when the server starts: the bind fails with a message naming the address and the recipe reports it, instead of a restart loop spinning. Pinned in Task 1 (bind error names the address) and Task 4 (the loop waits before retrying).
5. A failed rebuild in `laptop-server`: the last good server keeps running; the error is printed. Pinned in Task 4.

---

### Task 1: The server listens on a given address and names a reachable one

**Files:**
- Modify: `server/nova-server/src/main.rs` (args, bind, announcement, `Config.topics_url`)
- Modify: `server/nova-server/src/net.rs` (`Listeners::bind`)
- Test: `server/nova-server/tests/lifecycle.rs`

**Interfaces:**
- Produces: `nova-server --listen <IP>` (default `127.0.0.1`) and `--advertise <HOST>` (default: the listen address). The announcement's `control` is `<advertise>:<control port>`, its `topics` and `Welcome.topics_url` are `ws://<advertise>:<topics port>/topics`. `Listeners::bind(ip: std::net::IpAddr, control_port: u16, topics_port: u16) -> std::io::Result<Listeners>`.

- [ ] **Step 1: Write the failing tests** in `tests/lifecycle.rs`, following `announces_itself_and_logs_json_lines` (spawn with `ServerProcess::spawn`, read the announcement):
  - `listens_and_advertises_where_it_is_told`: `--listen 127.0.0.1 --advertise localhost --control-port 0 --topics-port 0`; assert the announcement's `control` starts with `localhost:` and `topics` starts with `ws://localhost:` and ends with `/topics`; connect the scripted client to `127.0.0.1:<that control port>` with the announced token and assert the `Welcome`'s `topics_url` equals the announced `topics`.
  - `a_listen_address_it_cannot_bind_is_an_error_naming_it`: `--listen 192.0.2.1` (TEST-NET, never local); assert exit code 2 and the log names `192.0.2.1`.
- [ ] **Step 2: Run** `cargo test -p nova-server --test lifecycle listens_ a_listen_` — expect FAIL (unknown argument).
- [ ] **Step 3: Implement.** `Args.listen: IpAddr` (default `127.0.0.1`), `Args.advertise: Option<String>`; `Listeners::bind` takes the address; the bind error log names `{listen}:{port}`; build `control`/`topics_url` from the advertise host and the bound ports. Update `main.rs`'s doc comment (it says it binds loopback). Existing callers of `Listeners::bind` pass `Ipv4Addr::LOCALHOST`.
- [ ] **Step 4: Run** `cargo test -p nova-server --test lifecycle` — expect PASS (all, including the existing ones).
- [ ] **Step 5: Commit** `feat(server): --listen and --advertise for a server reached from another machine`.

### Task 2: The plugin attaches to a server it did not start, and copies KSP's log

**Files:**
- Create: `plugins/Nova.Client/Attach.cs` (reads the attach setting)
- Create: `plugins/Nova.Client/LogCopy.cs` (Unity log to `PluginData/ksp.log`)
- Modify: `plugins/Nova.Client/NovaClient.cs` (`Awake`, `Drain`, the failure dialog, `Welcome` log line: all assume `server.Announcement` exists)
- Modify: `justfile` (recipe `harness-nova-attach`)
- Test: `just harness-nova-attach`

**Interfaces:**
- Consumes: Task 1's `--listen`/`--advertise` (the harness recipe uses loopback, so only the existing options are strictly needed).
- Produces: `Attach.Read(string modDirectory) -> Attach` with `string Control` (host:port), `string Token`, `string Source` (where it came from, for messages); returns `null` when there is no attach setting. Sources, first found wins: environment `NOVA_SERVER_ATTACH` (host:port) with `NOVA_SERVER_TOKEN`; else the file `<mod>/attach.txt` (in `GameData/Nova/`), lines `control=<host>:<port>` and `token=<token>` (blank lines and lines starting `#` ignored). A file or variable that is present but missing `control`, or has a `control` that is not `host:port`, throws `FormatException` naming the source and the problem. `LogCopy.Start(string path)` truncates the file and appends every `Application.logMessageReceivedThreaded` message (`[type] message`, the stack trace for errors and exceptions), thread-safe, flushed per line.

- [ ] **Step 1: Write the test recipe** `harness-nova-attach` in the justfile (after `harness-nova-failures`): depends on `harness-nova-install` and `server-build`; starts `target/debug/nova-server --control-port 47610 --topics-port 47611 --token attachtest --no-parent-watch --linger-secs 600 --dev-commands --data-dir target/ksp-harness-attach/data --gamedata <clone>/GameData` in the background (kill it on exit with a `trap`); runs `ksp-harness ... --ksp-env NOVA_SERVER_ATTACH=127.0.0.1:47610 --ksp-env NOVA_SERVER_TOKEN=attachtest run nova-connect nova-launch`; then asserts `<clone>/GameData/Nova/PluginData/ksp.log` exists and contains `connected to nova-server`. Then a second, negative run: KSP with `NOVA_SERVER_ATTACH=127.0.0.1:47619` (nothing listening) and `--allow-log-errors`, scenario `nova-no-server` (the one `harness-nova-failures` uses for a server that cannot start), asserting the failure is reported. If `nova-connect` or `nova-launch` read things only a plugin-started server has (its pid, `<KSP>/NovaData`), make them read the attach case's equivalents rather than skipping the check.
- [ ] **Step 2: Run** `just harness-nova-attach` — expect FAIL (the plugin starts its own server; no `ksp.log`).
- [ ] **Step 3: Implement** `Attach.cs` and `LogCopy.cs` as above. In `NovaClient.Awake`: `Attach.Read`; when non-null, skip `ServerProcess.Start` and connect to `attach.Control` with `attach.Token`, logging `attaching to nova-server at <control> (<source>)`, and call `LogCopy.Start(<mod>/PluginData/ksp.log)` (create the directory). A connect that fails (refused, timeout: give `TcpClient` a 10 s connect timeout in `Connection`) becomes `startFailure` with the address in the message. Every use of `server.Announcement`, `server.Running`, `server.ExitCode` copes with attach mode (no process; the dialog names the address instead of a local log path). `Goodbye` is still sent on quit.
- [ ] **Step 4: Run** `just client-build && just harness-nova-attach` — expect PASS; also `just harness-nova nova-connect nova-launch` — expect PASS (spawn mode unchanged).
- [ ] **Step 5: Commit** `feat(client): attach to a running nova-server; copy KSP's log to PluginData when attached`.

### Task 3: Nova's UI in KSP with Nova.Client

**Files:**
- Create: `plugins/Nova.Client.Dragonglass/ServerTopic.cs` (the `NovaServer` topic)
- Create: `plugins/Nova.Client.Dragonglass/SceneRoutes.cs` (scene registration)
- Modify: `plugins/Nova.Client/UiHandoff.cs` (a `Withdraw()` when the link fails or closes), `plugins/Nova.Client/NovaClient.cs` (call it from `Fail` and on quit)
- Modify: `plugins/Nova.Client.Dragonglass/VesselPointerTopic.cs` (its installer attaches the new topic too)
- Modify: `justfile` `client-install` (UI bundle)

**Interfaces:**
- Consumes: `UiHandoff.TopicsUrl`, `UiHandoff.TopicsToken`, `UiHandoff.Changed` (existing).
- Produces: Dragonglass topic `NovaServer`, wire `[url, token]` as a JSON array of two strings (`ui/apps/nova/src/server/connect.ts` `NovaServerTopic`); `["",""]` while there is no server. `UiHandoff.Withdraw()` sets both to `""` and raises `Changed`. Scene overrides `MAINMENU`→`@nova/mainmenu`, `FLIGHT`→`@nova/flight`, `EDITOR`→`@nova/editor` via `SceneMapTopic.Instance.SetOverride`, registered once at the main menu (as `legacy/Nova/NovaUiOverrideAddon.cs` does; not `RND`).

- [ ] **Step 1:** Implement `ServerTopic` (pattern: `VesselPointerTopic`: `MarkDirty` on `UiHandoff.Changed`, `WriteData` writes the array with JSON string escaping) and `SceneRoutes` (a `[KSPAddon(KSPAddon.Startup.MainMenu, true)]` behaviour; a warning, not an exception, when `SceneMapTopic.Instance` is null). Add `Withdraw()` and its two callers.
- [ ] **Step 2:** `client-install`: when Dragonglass is installed, also run `just ui-build` and copy `ui/apps/nova/dist/.` to `GameData/Nova/UI/` (the layout `just dist` used for Dragonglass's importmap).
- [ ] **Step 3: Run** `just client-build && just client-dragonglass-build && just ui-build` — expect all to build with no warnings new to these files; `just harness-nova nova-connect` — expect PASS (Dragonglass is absent headless: the new code must not run or must fail quietly there).
- [ ] **Step 4: Commit** `feat(client-dragonglass): NovaServer topic and Nova's scene routes; client-install installs the UI`.

The in-game check (the editor's craft bar shows the server's craft) is done by hand on the Mac after Task 4.

### Task 4: `just laptop`, `just laptop-server`, and where to read about them

**Files:**
- Modify: `justfile` (recipes `laptop`, `laptop-server`)
- Create: `tools/laptop-server.sh` (the restart loop; the recipe calls it)
- Modify: `CLAUDE.md` (a "Nova on the laptop" block in Build and test), `~/dev/workspace/laptop.md` (the Mac side: KSP at `~/devbox/nova/game-laptop` with only its `GameData` synced, Tailscale, Dragonglass version, where logs land)

**Interfaces:**
- Consumes: Task 1's options, Task 2's `attach.txt` format, Task 3's install of the Dragonglass DLL and UI.
- Produces: `just laptop [gamedata="game-laptop/GameData"]` and `just laptop-server`. Token file `nova-data/laptop/token` (created once with 32 random hex characters if absent, then reused).

- [ ] **Step 1:** `just laptop`: refuse if `<gamedata>` does not exist ("the laptop's GameData is not synced yet") or holds the old mod (`Nova/Nova.dll`); build `client-build`, `client-dragonglass-build`, `ui-build`; copy into `<gamedata>/Nova/` the files `client-install` copies except `bin/` and `Data/`, plus `Nova.Client.Dragonglass.dll` and `UI/`, file by file (leave `PluginData/` alone); write `<gamedata>/Nova/attach.txt` with `control=<tailscale ip -4>:47600` and the token.
- [ ] **Step 2:** `tools/laptop-server.sh`: build `nova-server` (release); then loop: start `target/release/nova-server --listen <tailnet ip> --advertise <tailnet ip> --control-port 47600 --topics-port 47601 --token <token> --no-parent-watch --linger-secs 86400 --dev-commands --data-dir nova-data/laptop --gamedata game-laptop/GameData --definitions data`; every second, if any file under `server/`, `proto/` or `data/` is newer than the last build, rebuild; on success stop the server (SIGTERM) and start the new one, on failure print the error and keep the running one; when the server exits by itself (KSP said goodbye), start it again after 1 s. If the server exits within 2 s of starting (cannot bind), print its last log line and wait 10 s before retrying. `just laptop-server` runs it in the foreground.
- [ ] **Step 3: Verify** on the dev box: `just laptop-server` in one shell; from another, the scripted client attached to `100.82.72.50:47600` with the token flies `slice` (`target/debug/nova-scripted-client --control 100.82.72.50:47600 --token <token>`); `touch data/Resources/Nova.toml` restarts the server within a few seconds (log line); a deliberate syntax error in a server source file leaves the old server running and prints the error.
- [ ] **Step 4:** Write the `CLAUDE.md` block (the two recipes, the logs: `nova-data/laptop/nova-server.log` and `game-laptop/GameData/Nova/PluginData/ksp.log`; the ~70 ms lag caveat from the spec) and the Mac side in `~/dev/workspace/laptop.md` (outside the repo: commit nothing there).
- [ ] **Step 5: Commit** `feat: just laptop and just laptop-server, Nova on the Mac against the dev box`.
