//! The core's state a load does not reset, carried in a journal's header
//! (docs/superpowers/specs/2026-12-19-black-box-design.md): [`Core::carry`]
//! takes it just before a load replaces the world, and
//! [`Core::apply_carried`] gives it to a core restored for the journal's
//! replay, whose first input is that load.
//!
//! Every field of [`Core`] is in one of these lists. A new field goes in
//! one of them, with its reason where it is not carried.
//!
//! Carried:
//! - `scenery`, `install_failure`; `physics`'s ground, requests, counters
//!   and shapes (`Physics::carry`);
//! - `terrain_revision`;
//! - `epoch`, `clock`, `lockstep`, `run`;
//! - the connections: `control_unwelcomed`, `control`, `control_client`,
//!   `client_scene`, `client_active`, `topic_conns`, `debug_conns`,
//!   `realtime_port`, `session_key`, `welcomes`, `control_sent`, `echo`,
//!   `announcement`;
//! - `last_separation`, `last_directive`, `directive_sent`;
//! - `background_advanced`, `osculating_checked`, `last_snapshot_ut`,
//!   `figures_at`, `stress_sent`, `legs_sent`;
//! - `in_game`, `launch_snapshot`, `prelaunch_snapshot`, `launch_terrain`,
//!   `prelaunch_history`, `saved`, `craft_files`, `launch_draft`,
//!   `launch_setup`, `launch_roster`, `last_payloads`, `aero_condition`;
//! - of `world`, its `terrain`, which a load merges into the new world's;
//!   and the whole world (`Carried.world`) for a start that keeps it: a
//!   game entered with no save to resume, or one that did not open.
//! - not a field but the data directory's craft files (`Carried.crafts`,
//!   [`Core::craft_files_carried`]): what `OpenCraft` and the craft list
//!   read after the load. They are read here, in the core, which already
//!   reads and writes that directory in the same calls (`read_craft_files`,
//!   `op_save_craft`), so the set is exactly what the core's own writes
//!   left at the load; read later on the journal's writer thread it could
//!   hold a file saved after the load. Replay writes them into its own data
//!   directory, with their modification times, before its first input
//!   (`journal::replay`).
//! - in the same way, the files in the saves directory that the load or a
//!   later save would find in its way (`Carried.saves`,
//!   [`Core::save_files_carried`]): what is done about them, and the player
//!   told, is then the same in the replay's own directory. That any other
//!   save is there changes no output, so it is not carried. What another
//!   program does to the files after the load is no input, and is not
//!   replayed; but a save it puts in the place of `persistent` begins a
//!   journal of its own when it is entered.
//!
//! Not carried:
//! - `cfg`: the header's `config`; `catalog`: its `catalog`; `bodies`: from
//!   the install report the catalogue took (`Core::restore`).
//! - `world` but its terrain: replaced by the load. What a vessel holds and
//!   a save does not (`sunlit`, `sunlight`, `ambient_atm`) is worked out
//!   from where it is before its first solve (`Core::sims_sync`).
//! - Reset by the load (`replace_world`): `sims` (its worker count may be
//!   any: the results do not depend on it), `comms` (built again from the
//!   catalogue and the bodies), `command_broadcast`, `command_jobs`,
//!   `remote_broadcasts`, `science_packets`, `split_from`, `bubble`,
//!   `active_position`, `end_flight`, `warp_limit`, `lagging`,
//!   `osculating`, `pending`, `out_full`, `out_parts`, `out_control`,
//!   `out_engines`, the bodies `physics` held, `input`, `samples`, `sample`,
//!   `input_vessel`, `last_velocity`, `gauges`, `gauges_now`, `told`,
//!   `history`, `unsaved_at`.
//! - Set by each input before it is read: `now`.
//! - Emptied by the end of every input: `topic_results`, `editor_shapes`,
//!   `out`.
//! - Worked out again from the document when it is wanted, each keyed by
//!   the document and its definitions, which the load replaces:
//!   `preview`, `preview_of`, `editor_aero`.
//! - `physics`'s made ground (`crate::made_ground`): which bodies have it
//!   follows from `cfg` and `bodies`; its patches are let go at a load, live
//!   and in replay, and made again under the new world's vessels. The
//!   changes made to it are the world's (`World::terrain_edits`): the load
//!   brings its own (`Core::follow_edits`).
//! - `ground_changes`: dropped by a load, and there are none before a game.
//! - `aero`: models kept by what they were built from; a rebuild is the
//!   same bits (the spec's choice).
//! - `own_saves`: of the files, not of the simulation. A save of the
//!   server's own is not in the replay's directory, and one that is not its
//!   own is carried there and is not the replay's own either.
//! - `saved_as`: of the game before a load, which drops it; there is none
//!   before a game.
//! - `held_save`: a restored core's, consumed by its first input.
//! - `journal_file`: the network layer's (`set_journal_file`), named on
//!   Status only; a replay records no journal.
//! - `trace`: the replay's tracer (`set_tracer`), never a live server's;
//!   write-only, so it changes no output, and set by the replay itself.
//!
//! Some answers of the debug channel are about the process, not the
//! simulation, and differ in a replay without its being wrong: `Status`'s
//! journal file (none), `inspect config`'s `data_dir` (the replay's
//! `--out`), and the serials of aerodynamic models (`AeroModelOf`, the
//! `aero` trace's builds), which count builds since the process began, and
//! a replay starts with no models kept. None of them is simulation state;
//! the record-and-replay tests compare every other output.

use std::collections::BTreeMap;

use super::*;
use crate::journal::pj;

fn terrain_to_proto(t: &BTreeMap<(u32, crate::ground::QuadKey), std::sync::Arc<crate::ground::TerrainQuad>>) -> Vec<nova_proto::v1::GroundQuad> {
    t.iter().map(|((body, k), q)| save::ground_quad_to_proto(*body, *k, q)).collect()
}

fn terrain_from_proto(t: &[nova_proto::v1::GroundQuad]) -> Result<BTreeMap<(u32, crate::ground::QuadKey), std::sync::Arc<crate::ground::TerrainQuad>>, String> {
    t.iter().map(|g| save::ground_quad_from_proto(g).map(|(k, q)| (k, std::sync::Arc::new(q)))).collect()
}

fn history_to_proto(h: &craft::History) -> pj::CraftHistory {
    let (undo, redo) = h.steps();
    pj::CraftHistory { undo: undo.iter().map(CraftDoc::to_proto).collect(), redo: redo.iter().map(CraftDoc::to_proto).collect() }
}

fn history_from_proto(catalog: &Catalog, h: &pj::CraftHistory) -> Result<craft::History, String> {
    let docs = |d: &[nova_proto::v1::CraftDocument]| d.iter().map(|d| CraftDoc::from_proto(catalog, d)).collect::<Result<Vec<_>, _>>();
    Ok(craft::History::from_steps(docs(&h.undo)?, docs(&h.redo)?))
}

/// Carried for a file that could not be read: no save and no craft file.
const DOES_NOT_OPEN: &[u8] = b"\xff";

impl Core {
    /// The state a load does not reset, as it is now (see the module).
    pub(super) fn carry(&self) -> pj::Carried {
        let c = &self.clock;
        pj::Carried {
            tick: c.tick,
            clock_ut: c.ut,
            clock_time: c.time,
            clock_rate: c.rate,
            clock_nominal: c.nominal,
            clock_paused: c.paused,
            anchor_ut: c.anchor_ut,
            anchor_tick: c.anchor_tick,
            epoch: self.epoch,
            run: self.run,
            lockstep: self.lockstep,
            terrain_revision: self.terrain_revision,
            terrain: terrain_to_proto(&self.world.terrain),
            launch_terrain: terrain_to_proto(&self.launch_terrain),
            scenery: self.scenery.values().map(crate::scenery_cache::SceneryRecord::to_proto).collect(),
            install_failure: self.install_failure.clone(),
            physics: Some(self.physics.carry(&self.world.terrain)),
            control_unwelcomed: self.control_unwelcomed.iter().copied().collect(),
            control: self.control,
            control_client: self.control_client.clone(),
            client_scene: self.client_scene.map(|s| scene_to_control(s) as i32),
            client_active: self.client_active,
            topic_conns: self
                .topic_conns
                .iter()
                .map(|(conn, t)| pj::TopicConnection {
                    conn: *conn,
                    welcomed: t.welcomed,
                    subs: t.subs.iter().map(|(sub, (kind, id))| pj::TopicSubscription { sub: *sub, kind: *kind as i32, id: *id }).collect(),
                })
                .collect(),
            debug_conns: self.debug_conns.iter().map(|(conn, d)| pj::DebugConnection { conn: *conn, welcomed: d.welcomed, client: d.client.clone() }).collect(),
            realtime_port: self.realtime_port as u32,
            session_key: self.session_key,
            welcomes: self.welcomes,
            control_sent: self.control_sent,
            echo_client_time: self.echo.0,
            echo_ticks: self.echo.1,
            announcement: self.announcement.clone(),
            last_separation: self.last_separation,
            last_directive: self.last_directive,
            directive_sent: self.directive_sent,
            background_advanced: self.background_advanced,
            osculating_checked: self.osculating_checked,
            last_snapshot_ut: self.last_snapshot_ut,
            figures_at: self.figures_at.iter().map(|(v, (at, burning))| pj::FiguresAt { vessel: *v, at: *at, burning: *burning }).collect(),
            stress_sent: self
                .stress_sent
                .iter()
                .map(|(v, (at, joints))| pj::StressSent {
                    vessel: *v,
                    at: *at,
                    joints: joints.iter().map(|(part, (force, torque))| pj::JointGauge { part: *part, force: *force, torque: *torque }).collect(),
                })
                .collect(),
            legs_sent: self.legs_sent.iter().map(|(v, (at, legs))| pj::LegsSent { vessel: *v, at: *at, legs: Some(legs.clone()) }).collect(),
            in_game: self.in_game,
            launch_snapshot: self.launch_snapshot.clone(),
            prelaunch_snapshot: self.prelaunch_snapshot.clone(),
            prelaunch_history: Some(history_to_proto(&self.prelaunch_history)),
            saved: self.saved.as_ref().map(|s| pj::SavedCraft { file: s.file.clone(), craft: Some(s.craft.to_proto()), name: s.name.clone(), description: s.description.clone() }),
            craft_files: self.craft_files.clone(),
            launch_draft: self.launch_draft.clone(),
            launch_setup: self.launch_setup.clone(),
            launch_roster: self.launch_roster.iter().map(|(name, alive, available)| pj::RosterState { name: name.clone(), alive: *alive, available: *available }).collect(),
            last_payloads: self.last_payloads.iter().map(|(launcher, payloads)| pj::LastPayloads { launcher: launcher.clone(), payloads: payloads.clone() }).collect(),
            aero_condition: Some(self.aero_condition.clone()),
            // Only a start that keeps the world carries it (`begin_journal`).
            world: None,
            // Read where the journal begins (`begin_journal`).
            crafts: Vec::new(),
            saves: Vec::new(),
        }
    }

    /// The craft files in the data directory, in name order, with their
    /// bytes and modification times (see the module). A file that cannot
    /// be read is carried as bytes that do not open: the craft list leaves
    /// out the one as the other, and a craft saved over it sets it aside.
    pub(super) fn craft_files_carried(&self) -> Vec<pj::CraftFileCarried> {
        let mut files: Vec<std::path::PathBuf> = match std::fs::read_dir(self.craft_dir()) {
            Ok(dir) => dir.filter_map(|e| e.ok()).map(|e| e.path()).collect(),
            Err(_) => Vec::new(),
        };
        files.sort();
        files
            .into_iter()
            .filter_map(|path| {
                let file = path.file_name()?.to_string_lossy().into_owned();
                let bytes = if save::aside_number(&file, "nvc").is_some() {
                    Vec::new()
                } else if path.extension().is_some_and(|x| x == "nvc") {
                    std::fs::read(&path).unwrap_or_else(|_| DOES_NOT_OPEN.to_vec())
                } else {
                    return None;
                };
                let modified_unix_ns = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX));
                Some(pj::CraftFileCarried { file, bytes, modified_unix_ns })
            })
            .collect()
    }

    /// The files in the saves directory the load or a save would find in its
    /// way, in name order (see the module). `new_game`: the load begins one,
    /// which keeps the old game's aside whatever they are.
    pub(super) fn save_files_carried(&self, new_game: bool) -> Vec<pj::SaveFileCarried> {
        self.save_files()
            .into_iter()
            .filter_map(|file| {
                if save::aside_number(&file, "nvs").is_some() {
                    return Some(pj::SaveFileCarried { file, bytes: Vec::new() });
                }
                let name = file.strip_suffix(".nvs").filter(|n| save::valid_name(n))?;
                let moved = new_game && GAME_SAVES.contains(&name);
                let in_the_way = !self.is_own_save(name) && (name == PERSISTENT || self.save_opens(name).is_err());
                if !(moved || in_the_way) {
                    return None;
                }
                let bytes = std::fs::read(self.save_path(name)).unwrap_or_else(|_| DOES_NOT_OPEN.to_vec());
                Some(pj::SaveFileCarried { file, bytes })
            })
            .collect()
    }

    /// Give a core (made on the header's catalogue and bodies) the state a
    /// journal carried. `Err` names what does not fit.
    pub(super) fn apply_carried(&mut self, c: &pj::Carried) -> Result<(), String> {
        self.clock = Clock {
            ut: c.clock_ut,
            time: c.clock_time,
            rate: c.clock_rate,
            nominal: c.clock_nominal,
            paused: c.clock_paused,
            tick: c.tick,
            anchor_ut: c.anchor_ut,
            anchor_tick: c.anchor_tick,
        };
        self.epoch = c.epoch;
        self.run = c.run;
        self.lockstep = c.lockstep;
        self.terrain_revision = c.terrain_revision;
        if let Some(bytes) = &c.world {
            let mut world = save::decode_on(&self.catalog, bytes, self.cfg.nova_terrain).map_err(|e| format!("the world carried: {e}"))?;
            world.kerbal_mass_kg = self.catalog.kerbal_mass_kg();
            world.play_by(self.cfg.rules);
            self.world = world;
        }
        self.world.terrain = terrain_from_proto(&c.terrain)?;
        self.launch_terrain = terrain_from_proto(&c.launch_terrain)?;
        self.scenery = c
            .scenery
            .iter()
            .map(|r| crate::scenery_cache::SceneryRecord::from_proto(r.clone()).map(|r| (r.site.clone(), r)).ok_or_else(|| format!("the scenery of {:?} is not a record", r.site)))
            .collect::<Result<_, String>>()?;
        self.install_failure = c.install_failure.clone();
        let physics = c.physics.as_ref().ok_or("no physics carried")?;
        let made = self.physics.terrains();
        self.physics = crate::physics::Physics::restore(physics, &self.world.terrain, &self.scenery, &self.bodies)?;
        self.physics.set_terrains(made);
        self.follow_edits();
        self.control_unwelcomed = c.control_unwelcomed.iter().copied().collect();
        self.control = c.control;
        self.control_client = c.control_client.clone();
        self.client_scene = match c.client_scene {
            Some(s) => Some(scene_from_control(s).ok_or_else(|| format!("scene {s} is not one"))?),
            None => None,
        };
        self.client_active = c.client_active;
        self.topic_conns = BTreeMap::new();
        for t in &c.topic_conns {
            let mut subs = BTreeMap::new();
            for s in &t.subs {
                let kind = tp::TopicKind::try_from(s.kind).map_err(|_| format!("topic kind {} is not one", s.kind))?;
                subs.insert(s.sub, (kind, s.id));
            }
            self.topic_conns.insert(t.conn, TopicConn { welcomed: t.welcomed, subs });
        }
        self.debug_conns = c.debug_conns.iter().map(|d| (d.conn, DebugConn { welcomed: d.welcomed, client: d.client.clone() })).collect();
        self.realtime_port = u16::try_from(c.realtime_port).map_err(|_| format!("port {} is not one", c.realtime_port))?;
        self.session_key = c.session_key;
        self.welcomes = c.welcomes;
        self.control_sent = c.control_sent;
        self.echo = (c.echo_client_time, c.echo_ticks);
        self.announcement = c.announcement.clone();
        self.last_separation = c.last_separation;
        self.last_directive = c.last_directive;
        self.directive_sent = c.directive_sent;
        self.background_advanced = c.background_advanced;
        self.osculating_checked = c.osculating_checked;
        self.last_snapshot_ut = c.last_snapshot_ut;
        self.figures_at = c.figures_at.iter().map(|f| (f.vessel, (f.at, f.burning))).collect();
        self.stress_sent = c.stress_sent.iter().map(|s| (s.vessel, (s.at, s.joints.iter().map(|j| (j.part, (j.force, j.torque))).collect()))).collect();
        self.legs_sent = c.legs_sent.iter().map(|s| (s.vessel, (s.at, s.legs.clone().unwrap_or_default()))).collect();
        self.in_game = c.in_game;
        self.launch_snapshot = c.launch_snapshot.clone();
        self.prelaunch_snapshot = c.prelaunch_snapshot.clone();
        self.prelaunch_history = match &c.prelaunch_history {
            Some(h) => history_from_proto(&self.catalog, h)?,
            None => craft::History::default(),
        };
        let saved = match &c.saved {
            Some(s) => {
                let craft = CraftDoc::from_proto(&self.catalog, s.craft.as_ref().ok_or("a saved craft without its document")?)?;
                Some(SavedCraft { file: s.file.clone(), craft, name: s.name.clone(), description: s.description.clone() })
            }
            None => None,
        };
        self.set_saved(saved);
        self.craft_files = c.craft_files.clone();
        self.launch_draft = c.launch_draft.clone();
        self.launch_setup = c.launch_setup.clone();
        self.launch_roster = c.launch_roster.iter().map(|r| (r.name.clone(), r.alive, r.available)).collect();
        self.last_payloads = c.last_payloads.iter().map(|p| (p.launcher.clone(), p.payloads.clone())).collect();
        self.aero_condition = c.aero_condition.clone().unwrap_or_else(crate::aero::default_condition);
        Ok(())
    }
}
