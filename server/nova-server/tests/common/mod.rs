//! Shared by the end-to-end tests: a real `nova-server` process in a
//! scratch data directory.
#![allow(dead_code)]

pub mod aero_flight;
pub mod made;
pub mod session;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use nova_scripted_client::{ScriptedClient, ServerProcess, TopicProbe};

pub struct TestServer {
    pub process: ServerProcess,
    pub data_dir: PathBuf,
    pub lockstep: bool,
}

static NEXT: AtomicU32 = AtomicU32::new(0);

/// `--dev`, whose ports are fixed, on free ones: a developer's server, or
/// another test's, may hold them.
pub const DEV_ON_FREE_PORTS: [&str; 9] = ["--dev", "--control-port", "0", "--topics-port", "0", "--debug-port", "0", "--realtime-port", "0"];

impl TestServer {
    /// Start the server as the mod would (no `--dev`, random token, random
    /// ports, a pipe on stdin), with `--lockstep` (and so
    /// `--dev-commands`): its clock moves only for
    /// the scripted client's samples, so that a flight runs as fast as the
    /// server computes it and lands on the same ticks every time.
    pub fn start(extra_args: &[&str]) -> Self {
        Self::spawn(extra_args, true)
    }

    /// As [`Self::start`], with the server's own clock paced by the wall.
    pub fn start_wall(extra_args: &[&str]) -> Self {
        Self::spawn(extra_args, false)
    }

    fn spawn(extra_args: &[&str], lockstep: bool) -> Self {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let data_dir = std::env::temp_dir().join(format!("nova-server-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        let mut args = vec!["--data-dir", data_dir.to_str().expect("utf-8 temp dir")];
        if lockstep {
            // A test mode: it comes with the development commands.
            args.push("--lockstep");
            if !extra_args.iter().any(|a| *a == "--dev-commands" || *a == "--dev") {
                args.push("--dev-commands");
            }
        }
        args.extend_from_slice(extra_args);
        // Development commands and whose ground only as the arguments say:
        // never from the environment the tests run in.
        let process = ServerProcess::spawn_without(Path::new(env!("CARGO_BIN_EXE_nova-server")), &args, &["NOVA_DEV_COMMANDS", "NOVA_TERRAIN"]).expect("start nova-server");
        TestServer { process, data_dir, lockstep }
    }

    pub fn client(&self) -> ScriptedClient {
        let a = &self.process.announcement;
        let c = if self.lockstep { ScriptedClient::connect_lockstep(&a.control, &a.token) } else { ScriptedClient::connect(&a.control, &a.token) };
        c.expect("control connection")
    }

    pub fn probe(&self) -> TopicProbe {
        let a = &self.process.announcement;
        TopicProbe::connect(&a.topics, &a.token).expect("topic connection")
    }

    /// A connection on the debug channel (development commands are on in
    /// lockstep, and wherever a test asks for them).
    pub fn debug(&self) -> nova_scripted_client::debug::DebugPeer {
        let a = &self.process.announcement;
        nova_scripted_client::debug::DebugPeer::connect(a.debug.as_deref().expect("a debug channel"), &a.token).expect("debug connection")
    }

    pub fn quicksave_path(&self) -> PathBuf {
        self.data_dir.join("saves").join("quicksave.nvs")
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.process.close_stdin();
        let _ = self.process.wait_exit(std::time::Duration::from_millis(500));
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

/// A part's strength, which every part file states (`[structure]`, in
/// `src/defs.rs`): for tests that write a part file, put last in it.
#[allow(dead_code)]
pub const STRUCTURE: &str = "\n[structure]\nbreaking_force_kn = 22\nbreaking_torque_knm = 22\ncrash_tolerance_m_s = 9\n";

/// The fixture GameData the server has compiled in, on disk: `PART`
/// configs under `NovaFixture`, Nova's definitions under `Nova/Data`.
pub fn fixture_gamedata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/GameData")
}

/// A GameData directory shaped like stock's: the slice craft's seven parts
/// in stock's format (fixtures/stock-shaped/README.txt).
pub fn stock_shaped_gamedata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/stock-shaped/GameData")
}

/// The definitions Nova ships (`data/`): the resources, and every stock and
/// ReStock Plus part that has a design.
pub fn shipped_definitions() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

/// How many definition files there are in `data/Parts/<origin>` (`Stock`,
/// `Restock`, `Nova`; empty for all three): tests derive the number of
/// parts from the files, never state it.
pub fn shipped_part_files(origin: &str) -> usize {
    let origins: Vec<&str> = if origin.is_empty() { vec!["Stock", "Restock", "Nova"] } else { vec![origin] };
    origins
        .iter()
        .map(|o| {
            std::fs::read_dir(shipped_definitions().join("Parts").join(o))
                .map(|rd| rd.filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "toml")).count())
                .unwrap_or(0)
        })
        .sum()
}

/// How many parts the fixture compiled into the server defines: its files
/// under `Nova/Data/Parts/` (`FIXTURE_DEFINITIONS`), but the groups.
pub fn fixture_part_files() -> usize {
    nova_server::catalog::FIXTURE_DEFINITIONS
        .iter()
        .filter(|(path, _)| path.starts_with("Nova/Data/Parts/") && !path.ends_with("/groups.toml"))
        .count()
}

/// The seven parts of the slice craft, which are all the stock-shaped
/// install has.
pub const SLICE_PARTS: [&str; 7] =
    ["probeCoreOcto.v2", "batteryBankMini", "fuelTankSmallFlat", "liquidEngine3.v2", "Decoupler.1", "fuelTank", "liquidEngine2.v2"];

/// The shipped definitions of the slice craft's parts, the shipped
/// resources, groups and crew: what an install pruned to those seven parts is
/// given. The
/// files are the shipped ones themselves, linked into a scratch directory
/// laid out as `data/` is.
pub fn slice_definitions() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let shipped = shipped_definitions().canonicalize().unwrap();
        let dir = std::env::temp_dir().join(format!("nova-slice-definitions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Parts/Stock")).unwrap();
        std::os::unix::fs::symlink(shipped.join("Resources"), dir.join("Resources")).unwrap();
        std::os::unix::fs::symlink(shipped.join("Crew"), dir.join("Crew")).unwrap();
        std::os::unix::fs::symlink(shipped.join("Parts/groups.toml"), dir.join("Parts/groups.toml")).unwrap();
        for part in SLICE_PARTS {
            let file = format!("Parts/Stock/{part}.toml");
            std::os::unix::fs::symlink(shipped.join(&file), dir.join(&file)).unwrap();
        }
        dir
    })
    .clone()
}

/// Attach nodes extracted from a real KSP (`just extract-attach-nodes`).
pub fn extracted_definitions() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/extracted")
}

/// What a server with no KSP runs the slice's stock parts on.
pub fn stock_definitions() -> Vec<PathBuf> {
    vec![slice_definitions(), extracted_definitions()]
}

/// The catalogue of the stock-shaped install, with no KSP connected.
pub fn stock_catalog() -> nova_server::catalog::Catalog {
    nova_server::catalog::Catalog::from_dirs(Some(&stock_shaped_gamedata()), &stock_definitions())
}

/// Server arguments for `gamedata` with these definitions.
pub fn server_args(gamedata: &Path, definitions: &[PathBuf]) -> Vec<String> {
    let mut args = vec!["--gamedata".to_string(), gamedata.to_str().unwrap().to_string()];
    for dir in definitions {
        args.extend(["--definitions".to_string(), dir.to_str().unwrap().to_string()]);
    }
    args
}

/// A scratch copy of a directory, to spoil.
pub fn copy_dir(from: &Path, name: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let to = std::env::temp_dir().join(format!("nova-scratch-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&to);
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let (src, dst) = (entry.path(), to.join(entry.file_name()));
            if src.is_dir() {
                copy(&src, &dst);
            } else {
                std::fs::copy(&src, &dst).unwrap();
            }
        }
    }
    copy(from, &to);
    to
}

/// The attach nodes a real KSP compiled, as the mod reports them: the
/// extracted file stands for KSP's prefabs.
pub fn ksp_nodes() -> std::collections::BTreeMap<String, nova_server::defs::NodeSet> {
    let files = nova_server::defs::read_dir(&extracted_definitions(), "extracted").expect("reading the extracted nodes");
    let read = nova_server::defs::read(&files);
    assert_eq!(read.problems, Vec::<String>::new());
    read.attach_nodes
}

pub fn node_to_proto(n: &nova_server::catalog::AttachNode) -> nova_proto::control::AttachNode {
    use nova_proto::control as cp;
    use nova_server::catalog::NodeKind;
    let v = |v: [f64; 3]| Some(cp::Vec3d { x: v[0], y: v[1], z: v[2] });
    cp::AttachNode {
        id: n.id.clone(),
        kind: match n.kind {
            NodeKind::Stack => cp::NodeKind::Stack,
            NodeKind::Dock => cp::NodeKind::Dock,
            NodeKind::Surface => cp::NodeKind::Surface,
        } as i32,
        position: v(n.position),
        orientation: v(n.orientation),
        size: n.size,
    }
}

/// A bounding box as KSP reports it: a part `2 * half_height` tall and
/// `diameter` across, about its origin.
pub fn bounds_to_proto(half_height: f64, diameter: f64) -> nova_proto::control::Bounds {
    use nova_proto::control as cp;
    let r = diameter / 2.0;
    cp::Bounds { min: Some(cp::Vec3d { x: -r, y: -half_height, z: -r }), max: Some(cp::Vec3d { x: r, y: half_height, z: r }) }
}

/// The fixture parts' bounding boxes, as KSP would report them: `(name,
/// half-height, diameter)`, m. Made up, of the size the fixture's configs
/// and nodes suggest.
pub const FIXTURE_BOUNDS: [(&str, f64, f64); 5] =
    [("probeCore", 0.2, 0.625), ("boosterTank", 1.5, 1.25), ("boosterEngine", 0.6, 1.25), ("decoupler", 0.1, 1.25), ("vacEngine", 0.4, 0.625)];

/// What a KSP that loaded `gamedata` would report: every part by name, as
/// plugins/Nova.Client does, with the attach nodes of its prefab and, for
/// the fixture's parts ([`FIXTURE_BOUNDS`]), its bounding box.
pub fn loaded_parts(gamedata: &Path) -> Vec<nova_proto::control::LoadedPart> {
    let nodes = ksp_nodes();
    let mut parts = Vec::new();
    for file in ksp_cfg::read_gamedata(gamedata).expect("reading GameData") {
        for node in file.parsed.root.nodes_named("PART") {
            let Some(name) = node.get("name") else { continue };
            let name = name.replace('_', ".");
            let set = nodes.get(&name).cloned().unwrap_or_default();
            let bounds = FIXTURE_BOUNDS.iter().find(|(n, _, _)| *n == name).map(|(_, h, d)| bounds_to_proto(*h, *d));
            parts.push(nova_proto::control::LoadedPart {
                name,
                attach_nodes: set.nodes.iter().map(node_to_proto).collect(),
                surface_node: set.surface.as_ref().map(node_to_proto),
                variants: set
                    .variants
                    .iter()
                    .map(|(variant, nodes)| nova_proto::control::VariantNodes {
                        variant: variant.clone(),
                        attach_nodes: nodes.iter().map(node_to_proto).collect(),
                        bounds: None,
                    })
                    .collect(),
                bounds,
            });
        }
    }
    parts
}

pub fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

/// Every definition Nova ships, every part taken on trust (no KSP, no
/// configs): for tests that build with any shipped part.
pub fn shipped_catalog() -> nova_server::catalog::Catalog {
    nova_server::catalog::Catalog::from_dirs(None, &[shipped_definitions()])
}

/// Nova's own parts' KSP `PART` configs (`parts/`), name and title.
pub fn nova_parts_gamedata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../parts")
}

/// The definitions of Nova's own parts (`data/Parts/Nova`).
pub fn nova_part_definitions() -> PathBuf {
    shipped_definitions().join("Parts/Nova")
}

/// The built-in fixture catalogue with Nova's payload parts beside it: the
/// fixture's configs and definitions, plus `NovaPayload` and `NovaPayloadAdapter`
/// (`parts/NovaPayload*/*.cfg` and `data/Parts/Nova/NovaPayload*.toml`).
pub fn payload_catalog() -> nova_server::catalog::Catalog {
    use nova_server::catalog::{Catalog, FIXTURE_CONFIGS, FIXTURE_DEFINITIONS};
    use nova_server::defs::SourceFile;
    let mut configs: Vec<ksp_cfg::File> = FIXTURE_CONFIGS
        .iter()
        .map(|(path, text)| ksp_cfg::File { path: path.to_string(), bytes: text.as_bytes().to_vec(), parsed: ksp_cfg::parse(text) })
        .collect();
    for dir in ["NovaPayload", "NovaPayloadAdapter"] {
        configs.extend(ksp_cfg::read_gamedata(&nova_parts_gamedata().join(dir)).expect("reading payload PART config"));
    }
    let mut definitions: Vec<SourceFile> =
        FIXTURE_DEFINITIONS.iter().map(|(path, text)| SourceFile { path: path.to_string(), text: text.to_string() }).collect();
    for name in ["NovaPayload.toml", "NovaPayloadAdapter.toml"] {
        let text = std::fs::read_to_string(nova_part_definitions().join(name)).expect("reading payload definition");
        definitions.push(SourceFile { path: format!("Nova/Data/Parts/Nova/{name}"), text });
    }
    Catalog::from_sources(Some(&configs), &definitions, "the built-in fixture and Nova's payload parts")
}

/// The payload catalogue with KSP's report for the fixture parts that have
/// a bounding box ([`FIXTURE_BOUNDS`]; the fixture's configs carry no
/// nodes): a `top` and a `bottom` node half the part's height above and
/// below its origin, every one of size 1 (1.25 m) but the decoupler's, of
/// `decoupler_size`, and its bounding box; the same for the crew pod. What
/// composition needs.
pub fn composing_catalog(decoupler_size: i32) -> nova_server::catalog::Catalog {
    use nova_proto::control as cp;
    use nova_server::catalog::{AttachNode, NodeKind};
    let mut c = payload_catalog();
    let node = |id: &str, y: f64, dir: f64, size: i32| AttachNode {
        id: id.to_string(),
        kind: NodeKind::Stack,
        position: [0.0, y, 0.0],
        orientation: [0.0, dir, 0.0],
        size,
    };
    // The crew pod too, so that crewed craft compose.
    let mut loaded: Vec<cp::LoadedPart> = FIXTURE_BOUNDS
        .iter()
        .chain(&[("crewPod", 0.5, 1.25)])
        .map(|(name, h, d)| {
            let size = if *name == "decoupler" { decoupler_size } else { 1 };
            cp::LoadedPart {
                name: name.to_string(),
                attach_nodes: vec![node_to_proto(&node("top", *h, 1.0, size)), node_to_proto(&node("bottom", -*h, -1.0, size))],
                surface_node: Some(node_to_proto(&node("srfAttach", 0.0, -1.0, size))),
                variants: vec![],
                bounds: Some(bounds_to_proto(*h, *d)),
            }
        })
        .collect();
    for name in ["NovaPayload", "NovaPayloadAdapter"] {
        // Their nodes are their shapes': what KSP says does not count.
        loaded.push(cp::LoadedPart { name: name.to_string(), attach_nodes: vec![], surface_node: None, variants: vec![], bounds: None });
    }
    // The fixture's launch site, reported back as KSP would report it.
    let site = c.site("LaunchPad").expect("the fixture's launch site").clone();
    let sites = [cp::LaunchSite { name: site.name, body: site.body, latitude: site.latitude, longitude: site.longitude, altitude: site.altitude }];
    c.accept_report(&loaded, &sites, &[site.body].into()).expect("the report is accepted");
    c
}

/// KSP's answer to `w` on flat ground `height_m` above the body's radius:
/// every quad asked for, built as stock builds one
/// (`nova_server::ground::build_quad`).
pub fn flat_quads(w: &nova_proto::control::TerrainWanted, bodies: &nova_sim::Ephemeris, height_m: f64) -> nova_proto::control::TerrainQuads {
    let b = bodies.bodies().iter().find(|b| b.id.0 == w.body).expect("the body");
    let radius = b.radius;
    quads_on(w, bodies, &move |_| radius + height_m)
}

/// KSP's answer to `w` on ground `radius_at` each body-fixed direction
/// from the body's centre.
pub fn quads_on(w: &nova_proto::control::TerrainWanted, bodies: &nova_sim::Ephemeris, radius_at: &dyn Fn(nova_physics::V3) -> f64) -> nova_proto::control::TerrainQuads {
    use nova_proto::control as cp;
    let b = bodies.bodies().iter().find(|b| b.id.0 == w.body).expect("the body");
    let lattice = b.surface.lattice.expect("the body's lattice");
    let quads = w
        .quads
        .iter()
        .map(|k| {
            let key = nova_server::ground::QuadKey { face: k.face, level: k.level, x: k.x, y: k.y };
            quad_to_proto(key, &nova_server::ground::build_quad(&lattice, key, radius_at))
        })
        .collect();
    cp::TerrainQuads { request_id: w.request_id, body: w.body, quads }
}

/// A quad as KSP sends it.
pub fn quad_to_proto(key: nova_server::ground::QuadKey, q: &nova_server::ground::TerrainQuad) -> nova_proto::control::TerrainQuad {
    use nova_proto::control as cp;
    cp::TerrainQuad {
        key: Some(cp::QuadKey { face: key.face, level: key.level, x: key.x, y: key.y }),
        vertices: q.vertices.iter().map(|v| cp::Vec3d { x: v[0], y: v[1], z: v[2] }).collect(),
        triangles: q.triangles.iter().flatten().copied().collect(),
    }
}

/// KSP's answer to every `TerrainWanted` in `out`: flat ground at the
/// body's radius, each quad asked for (architecture §5.10), each taken by
/// the server.
pub fn answer_terrain(core: &mut nova_server::core::Core, now: f64, out: &nova_server::core::Output) {
    use nova_proto::control as cp;
    for (_, m) in &out.control {
        let Some(cp::server_to_client::Kind::TerrainWanted(w)) = &m.kind else { continue };
        let id = u32::MAX - w.request_id;
        let quads = flat_quads(w, core.bodies(), 0.0);
        let answer = core.handle(now, nova_server::core::Input::Control(session::KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(cp::command::Op::TerrainQuads(quads)) })) }));
        let ok = answer.control.iter().any(|(_, m)| matches!(&m.kind, Some(cp::server_to_client::Kind::Result(r)) if r.id == id && r.status == cp::Status::Ok as i32));
        assert!(ok, "the server took the ground it asked for");
    }
}

/// Flat ground at the body's radius, every quad within `radius_m` of the
/// point under `position` (world, body-centred) now, asked for and sent
/// at once: for a test that puts a vessel low over open ground
/// (architecture §5.10).
pub fn ground_under(core: &mut nova_server::core::Core, now: f64, body: u32, position: [f64; 3], radius_m: f64) {
    use nova_proto::control as cp;
    let w = core.ask_ground_for_test(body, position, radius_m).expect("ground to ask for");
    let id = u32::MAX;
    let quads = flat_quads(&w, core.bodies(), 0.0);
    let answer = core.handle(now, nova_server::core::Input::Control(session::KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(cp::command::Op::TerrainQuads(quads)) })) }));
    let ok = answer.control.iter().any(|(_, m)| matches!(&m.kind, Some(cp::server_to_client::Kind::Result(r)) if r.id == id && r.status == cp::Status::Ok as i32));
    assert!(ok, "the server took the ground");
}

/// The player's controls as KSP sends them on the real-time channel
/// (proto/nova_realtime.proto), for the tick after the one `core` has run:
/// `axes` `[pitch, yaw, roll, x, y, z]` and the throttle. Applied at that
/// tick and in force until another is.
#[allow(dead_code)]
pub fn controls(core: &nova_server::core::Core, axes: [f64; 6], throttle: f64) -> nova_server::core::Input {
    let f = |x: f64| x as f32;
    let sample = nova_proto::realtime::ControlSample {
        tick: core.tick() + 1,
        pitch: f(axes[0]),
        yaw: f(axes[1]),
        roll: f(axes[2]),
        x: f(axes[3]),
        y: f(axes[4]),
        z: f(axes[5]),
        throttle: f(throttle),
        vessel: core.world().active_vessel,
    };
    nova_server::core::Input::Realtime(nova_proto::realtime::ClientPacket {
        client_time: 0.0,
        session_key: core.session_key().unwrap_or(0),
        epoch: core.epoch(),
        samples: vec![sample],
    })
}

/// Several PartUpdates as one, as the client holds them: each vessel once,
/// its parts' latest outputs, full if any was, its control the latest; the
/// tick and figures of the last. Empty for none.
pub fn merge_updates(updates: &[nova_proto::control::PartUpdates]) -> nova_proto::control::PartUpdates {
    use nova_proto::control as cp;
    let mut out = cp::PartUpdates::default();
    for u in updates {
        out.tick = u.tick;
        out.epoch = u.epoch;
        out.simulated_through_ut = u.simulated_through_ut;
        for v in &u.vessels {
            let i = match out.vessels.iter().position(|o| o.vessel == v.vessel) {
                Some(i) => i,
                None => {
                    out.vessels.push(cp::VesselOutput { vessel: v.vessel, ..Default::default() });
                    out.vessels.len() - 1
                }
            };
            let o = &mut out.vessels[i];
            if v.full {
                o.full = true;
                o.parts.clear();
            }
            if v.control.is_some() {
                o.control = v.control.clone();
            }
            for p in &v.parts {
                o.parts.retain(|q| q.part != p.part);
                o.parts.push(p.clone());
            }
        }
    }
    out
}
