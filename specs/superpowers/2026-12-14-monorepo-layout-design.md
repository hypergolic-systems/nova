# Monorepo layout

Date: 2026-12-14. Approved by the owner in conversation the same day.

## Intent

All Nova work happens in one repository, `~/dev/nova`, on `main`. Until now the work for the new architecture lived on `nova-server`, with ten more branches in sibling worktrees (`~/dev/nova-*`), and `main` still carried the old design. The layout should say what each part is.

## Goals

- `main` is the trunk. `nova-server` is merged into it; the sibling worktrees and their local branches are removed.
- Top-level directories by role: specs, server, plugins, ui, tools.
- Old-design code is kept only where porting still uses it.
- Everything builds and tests as before: Rust tests, the plugin build, the UI typecheck and build, the harness smoke run, CI.

Non-goals: Dragonglass stays its own repository. No change to what any code does.

## Approaches considered

1. **Rename in place on `main` after merging `nova-server`** (chosen). One history; `git mv` keeps blame.
2. Keep `crates/`, `mod/`, `docs/` and only document roles. Rejected: the names do not say what a part is, and the old and new KSP mods sit side by side in `mod/`.
3. Separate repositories per part. Rejected: the owner asked for one repository.

## Layout

```
specs/      was docs/: game-design, design/ (behaviour specs), architecture, solver-spec,
            topic-protocol, ui-design, stock-parts; superpowers/ (designs and plans)
server/     Rust: nova-server, nova-sim, nova-solver, nova-highs, nova-proto, nova-telemetry, ksp-cfg
plugins/    KSP mods: Nova.Client, Nova.Client.Dragonglass, Nova.TestDriver
ui/         unchanged
tools/      Rust: ksp-harness, scripted-client, save-cli, stock-census
legacy/     the old mod, kept for porting: Nova.Core, Nova, configs/ (ModuleManager overrides)
proto/  data/  external/  stubs/   unchanged
Cargo.toml (workspace: server/*, tools/*)   Nova.sln (plugins and legacy)   justfile
```

## Decisions

- **Legacy is kept only where porting uses it** (owner, 2026-12-14). Kept: `Nova.Core` and `Nova`, because the behaviour specs cite them as the source of their rules, the specs for the systems not yet extracted (command, thermal, comms, science, life support) will be extracted from them, and the flight vessel view is still fed by the old mod's topics. Also kept: `configs/overrides`, the input of `just port-parts` and the old mod's patches. Dropped: `Nova.Sim` (old headless host; nothing uses it), `Nova.Tests` (tests of the old engine) and `docs/lp_hygiene.md` (historical, inaccurate). All remain in git history.
- `ksp-cfg` goes in `server/` because `nova-server` depends on it. `scripted-client` goes in `tools/`; `nova-server` uses it only as a dev-dependency.
- One `Nova.sln` at the root. Projects keep their depth below the root, so the `..\..\stubs` paths in the project files stay valid.
- Future parallel work uses worktrees under `~/dev/nova/.worktrees/` (gitignored), cut from and merged back to `main`.
- Untracked UI screenshots in the old worktrees (`docs/ui-design/`) are copied into `specs/ui-design/` here before the worktrees are removed, and stay untracked.
- Path references in code comments, docs and CLAUDE.md are rewritten to the new paths.
- Landing on GitHub: push to the `nova-server` branch so draft PR #30 carries it, and merge #30 into `main` once CI is green.
