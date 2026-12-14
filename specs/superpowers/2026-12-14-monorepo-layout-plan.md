# Monorepo layout Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make `~/dev/nova` on `main` the one home of Nova, laid out as specs/server/plugins/ui/tools/legacy.

**Architecture:** `git mv` on `main` (already rebased onto `nova-server`), then path fixes in build files, code comments and docs, verified by every build and test the repo has.

**Tech Stack:** Cargo workspace, dotnet/MSBuild (.NET Framework 4.8 via Mono), npm/Vite, just, GitHub Actions.

**Spec:** `specs/superpowers/2026-12-14-monorepo-layout-design.md`

## Global Constraints

- Moves are `git mv`, never copy-and-delete, so history follows the files.
- No behaviour change. A move commit may change paths only.
- Never touch saves other than `nova-harness*`; only one KSP instance at a time.

## Review Focus

- A stale path in a string the build reads at run time (fixtures dir, data dir, harness driver path), not caught by compiling: covered by the Rust tests, `server-dev` start, and the harness smoke run in Task 3.
- `just` recipes nobody runs in CI (`port-parts`, `stock-census`, `client-install`, `dist`): Task 3 runs each that runs without KSP assets, `just --dry-run` the rest.
- UI imports of `../../proto` or `crates/` paths: Task 3 runs `ui-typecheck`, `ui-test`, `ui-build`.
- Markdown links between specs: Task 4 checks every relative link resolves.
- Agents opening sibling worktrees from memory: Task 5 rewrites the memory and CLAUDE.md.

---

### Task 1: Move the tree

**Files:** `docs/` → `specs/`; `crates/{nova-server,nova-sim,nova-solver,nova-highs,nova-proto,nova-telemetry,ksp-cfg}` → `server/`; `crates/{ksp-harness,scripted-client,save-cli,stock-census}` → `tools/`; `mod/{Nova.Client,Nova.Client.Dragonglass,Nova.TestDriver}` → `plugins/`; `mod/{Nova.Core,Nova}`, `configs/` → `legacy/`; `mod/Nova.sln` → `Nova.sln`. Delete `mod/Nova.Sim`, `mod/Nova.Tests`, `docs/lp_hygiene.md`.

- [ ] Step 1: `git mv` as above; `git rm -r` the three dropped paths.
- [ ] Step 2: Fix the build files: `Cargo.toml` members `["server/*", "tools/*"]`; cross-directory `path =` deps in `tools/*/Cargo.toml` and `server/nova-server/Cargo.toml` (`../../tools/scripted-client`, `../../server/<x>`); `build.rs` proto paths; `Nova.sln` project paths (`legacy\Nova.Core\...`, `legacy\Nova\...`, plus the three plugins), dropped projects removed; `.gitignore` (`legacy/**/build`, `plugins/**/build`, generated proto dirs, `.worktrees/`).
- [ ] Step 3: `cargo build --workspace --all-targets` — Expected: builds.
- [ ] Step 4: Commit `refactor: lay the repository out as specs, server, plugins, tools, legacy`.

### Task 2: Paths in recipes, CI, code and comments

**Files:** `justfile`, `.github/workflows/ci.yml`, `.claude/skills/**`, every file `git grep` finds with `crates/`, `mod/`, `docs/`, `configs/`.

- [ ] Step 1: Rewrite paths: `crates/<server crate>` → `server/<crate>`, `crates/<tool>` → `tools/<tool>`, `mod/Nova.Core` → `legacy/Nova.Core`, `mod/Nova/` → `legacy/Nova/`, `mod/Nova.Client*`/`mod/Nova.TestDriver` → `plugins/...`, `configs/` → `legacy/configs/`, `docs/` → `specs/`.
- [ ] Step 2: Remove the `sim-build`, `sim-run`, `mod-test` recipes and the CI C# test step; rename `mod-build` to `legacy-build` and add `plugins-build` for the client and test driver.
- [ ] Step 3: `git grep -nE '\b(crates|mod|configs)/|\bdocs/'` — Expected: only historical mentions (dated text in specs, decisions log).
- [ ] Step 4: Commit `refactor: point recipes, CI and references at the new layout`.

### Task 3: Verify

- [ ] `just rust-test` — PASS.
- [ ] `just legacy-build`, `just plugins-build` (and `Nova.Client.Dragonglass` with `$DRAGONGLASS_PATH`) — builds.
- [ ] `just ui-typecheck && just ui-test && just ui-build` — PASS; `just ui-test-server` — PASS.
- [ ] `just harness-smoke` and one `Nova.Client` scenario — exit 0.
- [ ] `just --dry-run dist`, `client-install`, `port-parts`, `stock-census` — paths resolve.

### Task 4: Docs and CLAUDE.md

- [ ] Rewrite CLAUDE.md's layout, build and transition sections for the new tree and for `main` as trunk; add the worktree rule (`.worktrees/`).
- [ ] Check every relative Markdown link under `specs/` and in CLAUDE.md resolves.
- [ ] Commit `docs: CLAUDE.md for the monorepo`.

### Task 5: Retire the worktrees and land

- [ ] Copy untracked `docs/ui-design/` screenshots from `~/dev/nova-server`, `~/dev/nova-ui-design`, `~/dev/nova-editor-ui` into `specs/ui-design/` (no overwrite); stop the stray Chrome in `nova-editor-ui`.
- [ ] `git worktree remove` each sibling; `git branch -d` each merged branch (including `nova-server` once pushed).
- [ ] Push `main` to `origin nova-server` (PR #30), wait for CI, merge #30.
- [ ] Update the worktree memory.
