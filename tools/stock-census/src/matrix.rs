//! The coverage matrix as data: what Nova must do about each stock module,
//! grouped into work items, and from that what each part needs.
//!
//! `specs/part-data.md` §8 states the design for each kind of module, and
//! `tools/stock-census/README.md` argues the entries. The tables in the
//! README are printed from this file, so a change of mind is made here
//! and the document's numbers follow.

use std::collections::BTreeSet;

use crate::model::Part;

/// What Nova does about a stock module.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Behaviour the server simulates (often with a KSP-side presentation).
    Sim,
    /// KSP-side behaviour of the Nova module, driven by server state.
    Ksp,
    /// The stock module stays on the prefab and runs as it is.
    Keep,
    /// Replaced wholesale by a Nova system, or simply gone.
    Drop,
    /// Undecided: the owner's call.
    Owner,
}

impl Class {
    pub fn label(self) -> &'static str {
        match self {
            Class::Sim => "simulate",
            Class::Ksp => "KSP-side",
            Class::Keep => "keep stock",
            Class::Drop => "drop",
            Class::Owner => "undecided",
        }
    }
}

/// When a part cannot do its job without the module's work item.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Blocking {
    Always,
    /// Never: the part does its job without it (looks, fidelity, a
    /// secondary function).
    Never,
    /// Not on a part of these categories, where it is a secondary function.
    Except(&'static [&'static str]),
    /// Only on a part of these categories.
    Only(&'static [&'static str]),
}

impl Blocking {
    fn on(self, category: &str) -> bool {
        match self {
            Blocking::Always => true,
            Blocking::Never => false,
            Blocking::Except(list) => !list.contains(&category),
            Blocking::Only(list) => list.contains(&category),
        }
    }
}

/// A work item: one thing to build, which several stock modules may lean on.
pub struct Item {
    pub id: &'static str,
    pub title: &'static str,
    /// "S", "M", "L"; "-" for what exists.
    pub size: &'static str,
    pub why: &'static str,
    /// Other items this one cannot be built without.
    pub needs: &'static [&'static str],
}

pub const EXISTS: &[&str] =
    &["mass", "tank", "battery", "engine", "decoupler", "command", "generator", "solar", "fuel-cell"];

/// Never built: the part is retired under a decision already taken.
pub const RETIRED: &str = "retired";

pub const ITEMS: &[Item] = &[
    Item { id: "mass", title: "Dry mass (structural part)", size: "-", why: "exists", needs: &[] },
    Item { id: "tank", title: "Tanks", size: "-", why: "exists", needs: &[] },
    Item { id: "battery", title: "Battery", size: "-", why: "exists", needs: &[] },
    Item { id: "engine", title: "Engine: one mode, vacuum Isp, throttle", size: "-", why: "exists", needs: &[] },
    Item { id: "decoupler", title: "Stack decoupler", size: "-", why: "exists", needs: &[] },
    Item { id: "command", title: "Uncrewed command with constant draw", size: "-", why: "exists", needs: &[] },
    Item { id: "generator", title: "Constant generator", size: "-", why: "exists", needs: &[] },
    Item { id: "solar", title: "Fixed solar panel", size: "-", why: "exists", needs: &[] },
    Item { id: "fuel-cell", title: "Fuel cell", size: "-", why: "exists", needs: &[] },
    Item { id: "defs", title: "A definition for the part, in what the schema already simulates", size: "S", why: "data only, but a design decision per part: nothing is generated into `data/` (specs/part-data.md, decision 1)", needs: &[] },
    Item { id: "keep", title: "Keep-list: selected stock modules stay on a taken-over prefab", size: "S", why: "a filter in Install.TakeOver plus a PAW/action scrub; the risk is in the list, not the code", needs: &[] },
    Item { id: "variants", title: "Part variants chosen on the server, applied in KSP", size: "M", why: "craft field + variant in the structure hash + per-variant mass/cost in the schema; the stock module applies meshes and nodes", needs: &["keep"] },
    Item { id: "decoupler-radial", title: "Radial decouplers", size: "S", why: "same server step as a stack decoupler; the joint is the surface attachment, the impulse sideways", needs: &[] },
    Item { id: "decoupler-omni", title: "Separators (both joints) and explosive-node choice", size: "S", why: "a split into three vessels; `Separate` already carries resulting vessels", needs: &[] },
    Item { id: "engine-plate", title: "Engine plates and dynamic nodes", size: "M", why: "node set chosen per craft (ModuleDynamicNodes), decoupling the node below, a shroud that follows length", needs: &["variants", "jettison"] },
    Item { id: "jettison", title: "Engine shrouds and jettisoned covers", size: "S", why: "shown iff the server says the bottom node is occupied and not yet staged; mesh ejected on the server's say", needs: &[] },
    Item { id: "engine-atm", title: "Engine thrust and Isp against pressure", size: "M", why: "Isp curve in the schema, static pressure already the server's (aero::air); thrust changes with altitude so mass flow becomes a held trajectory value", needs: &[] },
    Item { id: "engine-fx", title: "Engine effects, throttle animation, surface FX", size: "M", why: "KSP EFFECTS driven from thrust fraction and ignition state; no stock engine module to ask", needs: &[] },
    Item { id: "gimbal", title: "Gimbal", size: "M", why: "needs server-side attitude allocation (arch §5.1); the client only turns transforms", needs: &["attitude"] },
    Item { id: "attitude", title: "Attitude allocation on the server", size: "L", why: "one solve across gimbals, RCS, wheels and control surfaces per frame, limited by resources; the old design had it in C#", needs: &[] },
    Item { id: "alternator", title: "Alternator", size: "S", why: "an electrical output port on the engine process, proportional to activity", needs: &[] },
    Item { id: "srb", title: "Solid boosters", size: "S", why: "throttle locked, no shutdown, thrust curve; propellant private to the part", needs: &["defs"] },
    Item { id: "ion", title: "Electric (ion) engine", size: "S", why: "an engine with an electrical input port; the old design also had heat and trips", needs: &["defs"] },
    Item { id: "multimode", title: "Several engines or modes in one part", size: "M", why: "schema `[[engine]]` with a mode switch; server picks the active one; FX per mode", needs: &["engine-fx"] },
    Item { id: "jet", title: "Air-breathing engines and intakes", size: "L", why: "IntakeAir as a flow with no store whose supply depends on speed, density and intake area each frame; velocity and density thrust curves; spool-up", needs: &["engine-atm", "engine-fx"] },
    Item { id: "rcs", title: "RCS thrusters", size: "M", why: "per-nozzle throttles from allocation, force applied per transform, propellant as a process", needs: &["attitude", "defs"] },
    Item { id: "reaction-wheel", title: "Reaction wheels", size: "M", why: "torque from allocation applied by the client; electrical draw proportional to torque used", needs: &["attitude"] },
    Item { id: "sas", title: "SAS levels and autopilot", size: "S", why: "stock's autopilot stays in KSP; the Nova module must supply the SAS level the stripped ModuleSAS/ModuleCommand supplied", needs: &[] },
    Item { id: "command-full", title: "Command: hibernation, control points, control loss without power or link", size: "M", why: "control state is server state sent to the client; control points and hibernation are operations", needs: &[] },
    Item { id: "crew", title: "Crew aboard: seats, assignment, portraits, IVA, transfer", size: "L", why: "server roster mirrored into stock ProtoCrewMember for portraits/IVA; crewed command; arch milestone 8", needs: &[] },
    Item { id: "eva", title: "EVA: kerbals as vessels, ladders, seats, flags, EVA chute", size: "L", why: "stock KerbalEVA is a part with its own FSM and propellant; crew events are defined but unimplemented", needs: &["crew"] },
    Item { id: "parachute", title: "Parachutes", size: "M", why: "armed/deployed/cut is server state; deployment conditions and drag are KSP physics, reported as an event", needs: &[] },
    Item { id: "deploy", title: "Deployable parts and generic animations", size: "M", why: "one server ramp (solver §6.3) per deployable, rendered by sampling the animation; covers antennas, booms, bays, ladders, drills", needs: &[] },
    Item { id: "solar-deploy", title: "Deployable and tracking solar panels", size: "M", why: "deploy ramp, sun tracking and exposure; breakage in airflow is a client event", needs: &["deploy"] },
    Item { id: "light", title: "Lights", size: "S", why: "an on/off load on the server; Unity light and emissive from state", needs: &[] },
    Item { id: "thermal", title: "Heat as a resource: radiators, core heat", size: "L", why: "solver trajectories (first-order approach) and a heat bus; old design had RTG/NTR/ion/radiator on it", needs: &[] },
    Item { id: "ablator", title: "Ablative heat shields", size: "M", why: "ablation is driven by KSP's skin temperature each frame; the store is the server's: a client-reported consumption", needs: &["defs"] },
    Item { id: "control-surface", title: "Control surfaces and airbrakes", size: "M", why: "stock module computes lift; deflection demand and deploy state must come from the server", needs: &["keep", "attitude"] },
    Item { id: "cargo-bay", title: "Cargo and service bays (aero shielding, doors)", size: "M", why: "stock ModuleCargoBay stays for shielding but finds its door module by index", needs: &["keep", "deploy"] },
    Item { id: "fairing", title: "Procedural fairings", size: "L", why: "shape is craft data on the server, mesh and shielding in KSP, mass from the shape, ejection as a staged split of panels", needs: &["keep", "jettison"] },
    Item { id: "strut", title: "Struts (a joint between two parts)", size: "M", why: "the target is structure: it belongs in the craft document and the structure hash", needs: &[] },
    Item { id: "legs", title: "Landing legs", size: "M", why: "stock wheel physics stays; deploy state from the server; broken state is a client event", needs: &["keep", "deploy"] },
    Item { id: "wheels", title: "Wheels and landing gear: motors, steering, brakes", size: "L", why: "motor power depends on wheel speed each frame; steering/brake input; damage and repair", needs: &["keep", "deploy"] },
    Item { id: "docking", title: "Docking ports", size: "L", why: "acquire forces and the joint in KSP, `VesselsDocked` and undock-as-`Separate` on the protocol; old design reimplemented ModuleDockingNode in 622 lines", needs: &[] },
    Item { id: "grapple", title: "The claw", size: "L", why: "docking to an arbitrary surface point; the attach node is created at runtime", needs: &["docking", "deploy"] },
    Item { id: "launch-clamp", title: "Launch clamps", size: "M", why: "a ground anchor that is a part of the vessel until staged, then a debris vessel fixed to the pad; a generator while attached", needs: &[] },
    Item { id: "comms", title: "Nova comms: antennas, links, control over a link", size: "L", why: "world-level allocation (solver §5); replaces CommNet", needs: &[] },
    Item { id: "science", title: "Nova science: experiments, storage, lab", size: "L", why: "replaces stock R&D science; old design had two experiments and a data store", needs: &[] },
    Item { id: "inventory", title: "Inventories, cargo parts, EVA construction", size: "L", why: "parts as stored items with mass; building in flight is a structure change by a kerbal", needs: &["eva"] },
    Item { id: "deployed-science", title: "Breaking Ground deployed surface science", size: "L", why: "ground-placed parts as vessels with their own power and comms cluster", needs: &["inventory", "science", "comms"] },
    Item { id: "isru", title: "Resource harvesting and conversion", size: "L", why: "converters are plain processes; drills need a resource map, scanners and thermal efficiency", needs: &["thermal", "deploy", "defs"] },
    Item { id: "resource-ops", title: "Player resource operations: transfer, drain valve, dump", size: "S", why: "a drain is a process into a vent (solver §3.4); transfer is a timed edge", needs: &[] },
    Item { id: "robotics", title: "Breaking Ground robotics", size: "L", why: "servo targets are server state, joints are KSP physics; the structure is no longer rigid, so snapshots and reuse change", needs: &["keep"] },
    Item { id: "firework", title: "Fireworks launchers", size: "S", why: "a counter and an effect", needs: &[] },
    Item { id: "asteroids", title: "Asteroids, comets and the Sentinel telescope", size: "L", why: "procedural bodies as vessels; discovery; resource content", needs: &[] },
    Item { id: "life-support", title: "Life support (Nova's own; no stock module)", size: "L", why: "decision D10; cabin atmosphere, regulators, scrubbers (solver §3.4)", needs: &["crew"] },
    Item { id: "none", title: "Nothing to build", size: "-", why: "the function is gone or replaced by a decision already taken", needs: &[] },
    Item { id: RETIRED, title: "Retired by decision D8", size: "-", why: "no fuel lines", needs: &[] },
    Item { id: "unclassified", title: "A module this matrix has no row for (another mod's)", size: "-", why: "only on an install with other mods: stock has none", needs: &[] },
];

pub fn item(id: &str) -> &'static Item {
    ITEMS.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no work item {id:?}"))
}

/// One row of the matrix: a stock module.
pub struct Row {
    pub module: &'static str,
    pub class: Class,
    /// The work item that makes the module's function exist again.
    pub item: &'static str,
    pub blocking: Blocking,
    pub note: &'static str,
}

const PODS: &[&str] = &["Pods"];
const WHEEL: &str = "wheels";

macro_rules! row {
    ($m:literal, $c:ident, $i:expr, $b:expr, $n:literal) => {
        Row { module: $m, class: Class::$c, item: $i, blocking: $b, note: $n }
    };
}

use Blocking::{Always, Except, Never, Only};

/// Every module a stock `PART` config names. The item given here is the
/// default; [`needs`] refines some by the module's fields.
pub const ROWS: &[Row] = &[
    // --- Propulsion -------------------------------------------------------
    row!("ModuleEngines", Sim, "engine", Always, "thrust and propellant on the server; by fields also srb, ion, jet, engine-atm"),
    row!("ModuleEnginesFX", Sim, "engine", Always, "the same module with named effects"),
    row!("MultiModeEngine", Sim, "multimode", Always, "switches between two ModuleEnginesFX"),
    row!("ModuleGimbal", Ksp, "gimbal", Never, "client rotates gimbal transforms to the server's deflection"),
    row!("ModuleAlternator", Sim, "alternator", Never, "EC from engine activity"),
    row!("FXModuleAnimateThrottle", Ksp, "engine-fx", Never, "samples an animation by throttle or heat; asks the stock engine module, which is gone"),
    row!("ModuleSurfaceFX", Ksp, "engine-fx", Never, "ground dust under the exhaust; asks the stock engine module for thrust"),
    row!("ModuleJettison", Ksp, "jettison", Never, "engine shroud / heat-shield cover; today hidden for good"),
    row!("ModuleRCSFX", Sim, "rcs", Except(PODS), "per-nozzle thrust and propellant"),
    row!("FXModuleAnimateRCS", Ksp, "rcs", Never, "nozzle glow from RCS thrust"),
    row!("ModuleResourceIntake", Sim, "jet", Always, "produces IntakeAir from airspeed and density"),
    // --- Control and command ----------------------------------------------
    row!("ModuleCommand", Sim, "command", Always, "uncrewed exists; crewed needs crew; hibernation and control loss are command-full"),
    row!("ModuleProbeControlPoint", Drop, "comms", Never, "stock's remote-pilot relay rule; Nova comms decides who controls what"),
    row!("ModuleReactionWheel", Sim, "reaction-wheel", Except(PODS), "torque applied by the client, EC on the server"),
    row!("ModuleSAS", Ksp, "sas", Except(PODS), "supplies the SAS level stock's autopilot checks"),
    row!("ModuleKerbNetAccess", Drop, "comms", Never, "KerbNet is dropped with CommNet; nothing replaces it unless the owner wants it"),
    // --- Electrical -------------------------------------------------------
    row!("ModuleDeployableSolarPanel", Sim, "solar-deploy", Always, "fixed panels are covered today; deployable/tracking ones need deploy state and sun exposure"),
    row!("ModuleGenerator", Sim, "generator", Always, "RTG, launch-clamp ground power"),
    row!("ModuleResourceConverter", Sim, "fuel-cell", Always, "fuel cells exist; ISRU converters are isru"),
    row!("ModuleLight", Sim, "light", Except(PODS), "an EC load with a switch; the lamp is drawn from state"),
    row!("ModuleColorChanger", Keep, "keep", Never, "tints a material; driven by ModuleLight, ModuleAblator or an animation, so it follows whoever replaces those"),
    // --- Thermal ----------------------------------------------------------
    row!("ModuleActiveRadiator", Sim, "thermal", Always, "moves heat from other parts for EC"),
    row!("ModuleDeployableRadiator", Ksp, "thermal", Always, "the deploy half of a folding radiator"),
    row!("ModuleCoreHeat", Sim, "thermal", Except(&["Electrical"]), "the core-temperature model of drills, converters and the RTG"),
    row!("ModuleOverheatDisplay", Drop, "thermal", Never, "a PAW readout; the UI shows server heat"),
    row!("ModuleAblator", Owner, "ablator", Always, "consumes Ablator from KSP's skin temperature: a store the server owns, changed by physics the client owns"),
    row!("ModuleConductionMultiplier", Keep, "keep", Never, "a constant in stock's part-to-part conduction; no state"),
    row!("ModuleAnimateHeat", Keep, "keep", Never, "glow from the part's temperature; reads only Part.temperature"),
    // --- Structure and separation -------------------------------------------
    row!("ModuleDecouple", Sim, "decoupler", Always, "stack decouplers exist; separators and engine plates do not"),
    row!("ModuleAnchoredDecoupler", Sim, "decoupler-radial", Always, "radial decouplers"),
    row!("ModuleToggleCrossfeed", Drop, "none", Never, "crossfeed switch; under D8 propellant reach comes from staging and feed marks"),
    row!("CModuleFuelLine", Drop, RETIRED, Always, "fuel lines are out (D8)"),
    row!("CModuleStrut", Ksp, "strut", Always, "a joint to a second part"),
    row!("CModuleLinkedMesh", Ksp, "strut", Never, "the stretched mesh of a strut or fuel line"),
    row!("ModuleDynamicNodes", Ksp, "engine-plate", Always, "attach-node sets chosen in the editor"),
    row!("ModuleStructuralNode", Ksp, "fairing", Never, "shows a truss when a node is in use (fairing interstage, engine plates)"),
    row!("ModuleStructuralNodeToggle", Ksp, "fairing", Never, "the editor switch for those nodes"),
    row!("ModuleProceduralFairing", Ksp, "fairing", Always, "player-drawn shell: mesh, mass, shielding, ejection"),
    row!("ModuleCargoBay", Keep, "cargo-bay", Always, "aero/thermal shielding of what is inside; physics only, but tied to a door module by index"),
    row!("ModuleServiceModule", Ksp, "jettison", Always, "Making History service-module shell that is thrown off"),
    row!("ModulePartVariants", Ksp, "variants", Never, "the default variant works; choosing one is craft data"),
    row!("ModuleMirrorPlacement", Keep, "keep", Never, "editor only: flips a model under mirror symmetry"),
    row!("ModulePhysicMaterial", Keep, "keep", Always, "sets the collider's friction; that is all a grip pad is"),
    row!("LaunchClamp", Ksp, "launch-clamp", Always, "anchors the vessel to the ground until staged"),
    // --- Aerodynamics -------------------------------------------------------
    row!("ModuleLiftingSurface", Keep, "keep", Only(&["Aero"]), "lift and drag from airflow; no resources, no persistent state"),
    row!("ModuleControlSurface", Ksp, "control-surface", Always, "a lifting surface that deflects on input and can be deployed"),
    row!("ModuleAeroSurface", Ksp, "control-surface", Always, "the airbrake: a control surface on the brakes group"),
    row!("ModuleParachute", Ksp, "parachute", Always, "staged; opens on pressure and altitude; drag and animation"),
    row!("ModuleDragModifier", Keep, "parachute", Never, "drag-cube multipliers per parachute state"),
    // --- Deployment and animation ---------------------------------------------
    row!("ModuleAnimateGeneric", Ksp, "deploy", Except(&["Pods", "Engine", "Aero", "Electrical"]), "a toggled animation: bay doors, inflatable shield, cabin lights, nozzles"),
    row!("ModuleAnimationGroup", Ksp, "deploy", Always, "deploy/retract that gates another module (drills, scanners, ISRU)"),
    row!("ModuleDeployablePart", Ksp, "deploy", Always, "base deployable (the magnetometer boom)"),
    row!("ModuleDeployableAntenna", Ksp, "deploy", Always, "an antenna that unfolds; gates the transmitter"),
    row!("RetractableLadder", Ksp, "deploy", Always, "ladder extend/retract"),
    row!("FXModuleLookAtConstraint", Keep, "keep", Never, "aims model pieces at each other (leg pistons, gimbal actuators); no state"),
    row!("FXModuleConstrainPosition", Keep, "keep", Never, "pins model pieces together; no state"),
    row!("FlagDecal", Keep, "keep", Never, "paints the mission flag on the part"),
    row!("FlagDecalBackground", Keep, "keep", Always, "the flag parts: a FlagDecal with size variants"),
    // --- Wheels and legs ------------------------------------------------------
    row!("ModuleWheelBase", Keep, WHEEL, Always, "the wheel collider and its physics"),
    row!("ModuleWheelSuspension", Keep, WHEEL, Always, "spring and damper"),
    row!("ModuleWheelBogey", Keep, WHEEL, Never, "bogey alignment on the big gear"),
    row!("ModuleWheelLock", Keep, WHEEL, Never, "locks a leg's suspension when retracted"),
    row!("ModuleWheelDeployment", Ksp, WHEEL, Always, "extend/retract"),
    row!("ModuleWheelDamage", Ksp, WHEEL, Never, "breaks under load; broken is state the server must hold"),
    row!("ModuleWheelSteering", Ksp, WHEEL, Always, "steers on input"),
    row!("ModuleWheelBrakes", Ksp, WHEEL, Always, "brake torque on the brakes group"),
    row!("ModuleWheelMotor", Sim, WHEEL, Always, "drive torque for EC"),
    row!("ModuleWheelMotorSteering", Sim, WHEEL, Always, "differential steering by motor"),
    row!("ModuleStatusLight", Ksp, WHEEL, Never, "gear-down lamp"),
    // --- Docking --------------------------------------------------------------
    row!("ModuleDockingNode", Ksp, "docking", Always, "acquire, latch, undock, crossfeed, target"),
    row!("ModuleGrappleNode", Ksp, "grapple", Always, "the claw"),
    // --- Crew and EVA ------------------------------------------------------------
    row!("KerbalEVA", Ksp, "eva", Always, "the kerbal on EVA: a part with a state machine, jetpack and inventory"),
    row!("ModuleEvaChute", Ksp, "eva", Never, "the kerbal's personal parachute"),
    row!("ModuleTripLogger", Drop, "eva", Never, "stock's flight log for experience; career state is the server's"),
    row!("KerbalSeat", Ksp, "eva", Always, "external command seat: a kerbal boards a part"),
    row!("FlagSite", Owner, "eva", Always, "a planted flag: a vessel of one part with a plaque"),
    row!("ModuleExperienceManagement", Drop, "science", Never, "levels crew up in the lab; crew experience is the server's"),
    // --- Science -------------------------------------------------------------------
    row!("ModuleScienceExperiment", Drop, "science", Except(PODS), "stock experiments; replaced by Nova science"),
    row!("ModuleScienceContainer", Drop, "science", Except(PODS), "stock data storage; replaced by Nova data storage"),
    row!("ModuleScienceLab", Drop, "science", Always, "the mobile lab"),
    row!("ModuleScienceConverter", Drop, "science", Always, "data to science over time"),
    row!("ModuleEnviroSensor", Drop, "science", Always, "a PAW readout of pressure, temperature, gravity, acceleration"),
    row!("ModuleRobotArmScanner", Drop, "science", Always, "Breaking Ground rover arms: an animated experiment on a surface feature"),
    row!("SentinelModule", Owner, "asteroids", Always, "maps asteroids for contracts"),
    // --- Comms -----------------------------------------------------------------------
    row!("ModuleDataTransmitter", Drop, "comms", Except(PODS), "CommNet antenna; replaced by Nova's antenna model"),
    // --- Resources and ISRU -------------------------------------------------------------
    row!("ModuleResourceHarvester", Owner, "isru", Always, "drills Ore from a body"),
    row!("ModuleAsteroidDrill", Owner, "isru", Never, "drills an asteroid"),
    row!("ModuleCometDrill", Owner, "isru", Never, "drills a comet"),
    row!("ModuleOrbitalSurveyor", Owner, "isru", Always, "orbital resource survey"),
    row!("ModuleOrbitalScanner", Owner, "isru", Never, "the survey's map overlay"),
    row!("ModuleResourceScanner", Owner, "isru", Always, "resource concentration readout"),
    row!("ModuleBiomeScanner", Owner, "isru", Never, "surface biome analysis"),
    row!("ModuleAnalysisResource", Owner, "isru", Never, "surface sample readout"),
    row!("ModuleAsteroidAnalysis", Owner, "isru", Never, "asteroid sample"),
    row!("ModuleCometAnalysis", Owner, "isru", Never, "comet sample"),
    row!("ModuleGPS", Owner, "isru", Never, "position and biome readout"),
    row!("ModuleResourceDrain", Sim, "resource-ops", Always, "the release valve: vents chosen resources, with thrust"),
    row!("ModuleFuelJettison", Sim, "resource-ops", Never, "an EVA 'dump the tank' button"),
    row!("ModuleAsteroid", Owner, "asteroids", Always, "a procedural asteroid"),
    row!("ModuleAsteroidInfo", Owner, "asteroids", Never, "its mass and resources"),
    row!("ModuleAsteroidResource", Owner, "asteroids", Never, "its ore content"),
    row!("ModuleComet", Owner, "asteroids", Always, "a procedural comet"),
    row!("ModuleCometInfo", Owner, "asteroids", Never, ""),
    row!("ModuleCometResource", Owner, "asteroids", Never, ""),
    // --- Inventory and ground parts --------------------------------------------------------
    row!("ModuleCargoPart", Owner, "inventory", Only(&["Cargo"]), "marks a part as storable in an inventory or placeable on EVA; the whole point of the Cargo items, incidental elsewhere"),
    row!("ModuleInventoryPart", Owner, "inventory", Except(PODS), "an inventory with slots, volume and mass limits"),
    row!("ModuleGroundPart", Owner, "inventory", Always, "a part placed on the ground by a kerbal"),
    row!("ModuleGroundSciencePart", Owner, "deployed-science", Always, "deployed power unit"),
    row!("ModuleGroundExperiment", Owner, "deployed-science", Always, "deployed experiment"),
    row!("ModuleGroundExpControl", Owner, "deployed-science", Always, "deployed control station"),
    row!("ModuleGroundCommsPart", Owner, "deployed-science", Always, "deployed dish"),
    // --- Robotics ----------------------------------------------------------------------------
    row!("ModuleRoboticServoHinge", Ksp, "robotics", Always, ""),
    row!("ModuleRoboticServoPiston", Ksp, "robotics", Always, ""),
    row!("ModuleRoboticServoRotor", Ksp, "robotics", Always, "also the turboshaft and electric rotors"),
    row!("ModuleRoboticRotationServo", Ksp, "robotics", Always, ""),
    row!("ModuleRoboticController", Sim, "robotics", Always, "the KAL-1000 sequencer"),
    row!("ModuleResourceAutoShiftState", Sim, "robotics", Never, "cuts a servo's draw when the resource runs out"),
    // --- Odds ----------------------------------------------------------------------------------
    row!("ModuleTestSubject", Drop, "none", Never, "contract part tests; stock contracts are dropped"),
    row!("ModulePartFirework", Owner, "firework", Always, "fireworks"),
];

pub fn row(module: &str) -> Option<&'static Row> {
    ROWS.iter().find(|r| r.module == module)
}

/// One thing a part needs: a work item, whether the part is useless without
/// it, and what on the part asks for it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Need {
    pub item: &'static str,
    pub blocking: bool,
    pub from: String,
}

pub const PROPELLANTS_DEFINED: &[&str] = &["LiquidFuel", "Oxidizer"];

fn propellants(module: &crate::model::Module) -> Vec<&str> {
    module.node.nodes_named("PROPELLANT").filter_map(|p| p.get("name")).collect()
}

/// A solar panel the existing `[solar]` component describes: it does not
/// unfold and does not turn.
pub fn fixed_panel(module: &crate::model::Module) -> bool {
    let animated = module.get("animationName").is_some_and(|a| !a.is_empty());
    let tracks = module.get("isTracking").map_or(true, |v| v.eq_ignore_ascii_case("true"));
    !animated && !tracks
}

/// A converter that is a fuel cell: its only output is electric charge.
pub fn is_fuel_cell(module: &crate::model::Module) -> bool {
    let outputs: Vec<&str> = module.node.nodes_named("OUTPUT_RESOURCE").filter_map(|o| o.get("ResourceName")).collect();
    !outputs.is_empty() && outputs.iter().all(|o| *o == "ElectricCharge")
}

/// Everything `part` needs, deduplicated: a blocking need wins over a
/// non-blocking one for the same item.
pub fn needs(part: &Part) -> Vec<Need> {
    let mut out: Vec<Need> = Vec::new();
    let mut add = |item: &'static str, blocking: bool, from: &str| {
        if item == "none" {
            return;
        }
        out.push(Need { item, blocking, from: from.to_string() });
    };
    let cat = part.category.as_str();
    add("mass", true, "PART");
    if part.crew > 0 {
        add("crew", true, "CrewCapacity");
        add("life-support", false, "CrewCapacity");
    }
    for r in &part.resources {
        match r.name.as_str() {
            "ElectricCharge" => add("battery", true, "RESOURCE ElectricCharge"),
            "Ablator" => add("ablator", true, "RESOURCE Ablator"),
            "IntakeAir" => add("jet", true, "RESOURCE IntakeAir"),
            "EVA Propellant" => add("eva", true, "RESOURCE EVA Propellant"),
            name => {
                add("tank", true, "RESOURCE");
                if !PROPELLANTS_DEFINED.contains(&name) {
                    add("defs", true, &format!("RESOURCE {name}"));
                }
            }
        }
    }
    let engines = part.modules.iter().filter(|m| m.name == "ModuleEngines" || m.name == "ModuleEnginesFX").count();
    let wheel_item: &'static str =
        if ["ModuleWheelMotor", "ModuleWheelMotorSteering", "ModuleWheelSteering", "ModuleWheelBrakes"].iter().any(|m| part.has(m)) {
            "wheels"
        } else {
            "legs"
        };
    for m in &part.modules {
        let Some(row) = row(&m.name) else {
            add("unclassified", true, &m.name);
            continue;
        };
        let blocking = row.blocking.on(cat);
        match m.name.as_str() {
            "ModuleEngines" | "ModuleEnginesFX" => {
                add("engine", true, &m.name);
                let fuel = propellants(m);
                if fuel.contains(&"IntakeAir") {
                    add("jet", true, "PROPELLANT IntakeAir");
                }
                if fuel.contains(&"SolidFuel") {
                    add("srb", true, "PROPELLANT SolidFuel");
                }
                if fuel.contains(&"ElectricCharge") {
                    add("ion", true, "PROPELLANT ElectricCharge");
                }
                for f in &fuel {
                    if !PROPELLANTS_DEFINED.contains(f) && !["IntakeAir", "ElectricCharge"].contains(f) {
                        add("defs", true, &format!("PROPELLANT {f}"));
                    }
                }
                if engines > 1 {
                    add("multimode", true, "several engine modules");
                }
                // Every stock engine has an Isp that falls with pressure.
                add("engine-atm", false, "atmosphereCurve");
                add("engine-fx", false, "EFFECTS");
            }
            "ModuleCommand" => {
                if m.number("minimumCrew").unwrap_or(1.0) > 0.0 {
                    add("crew", true, "ModuleCommand minimumCrew");
                } else {
                    add("command", true, &m.name);
                }
                add("command-full", false, &m.name);
            }
            "ModuleDecouple" => {
                if m.flag("isEnginePlate") {
                    add("engine-plate", true, "ModuleDecouple isEnginePlate");
                } else if m.flag("isOmniDecoupler") {
                    add("decoupler-omni", true, "ModuleDecouple isOmniDecoupler");
                } else {
                    add("decoupler", true, &m.name);
                }
            }
            "ModuleDeployableSolarPanel" => {
                if fixed_panel(m) {
                    add("solar", true, &m.name);
                } else {
                    add("solar-deploy", true, &m.name);
                }
            }
            "ModuleResourceConverter" => {
                if is_fuel_cell(m) {
                    add("fuel-cell", true, &m.name);
                } else {
                    add("isru", true, &m.name);
                }
            }
            "ModuleDeployableAntenna" | "ModuleDeployableRadiator" => {
                add("deploy", blocking, &m.name);
                add(row.item, blocking, &m.name);
            }
            // On 359 parts, and incidental on all but the Cargo items: not
            // counted as a need of the part elsewhere.
            "ModuleCargoPart" if !blocking => {}
            name if name.starts_with("ModuleWheel") || name == "ModuleStatusLight" => add(wheel_item, blocking, name),
            _ => add(row.item, blocking, &m.name),
        }
    }
    // One entry per item; blocking wins.
    out.sort_by(|a, b| a.item.cmp(b.item).then(b.blocking.cmp(&a.blocking)));
    out.dedup_by(|b, a| a.item == b.item);
    out
}

/// A proposed milestone: the work items it adds.
pub struct Milestone {
    pub id: &'static str,
    pub title: &'static str,
    pub items: &'static [&'static str],
}

pub const MILESTONES: &[Milestone] = &[
    Milestone { id: "S0", title: "Today: what the server already simulates", items: EXISTS },
    Milestone {
        id: "S1",
        title: "Airframe: definitions for parts that need nothing else, kept stock aero/visual modules, all decouplers",
        items: &["defs", "keep", "decoupler-radial", "decoupler-omni", "jettison", "strut", "variants"],
    },
    Milestone {
        id: "S2",
        title: "Uncrewed orbital rocket with attitude control: gimbal, reaction wheels, RCS, SAS, SRBs, atmosphere, effects, parachute, clamps",
        items: &[
            "engine-atm", "engine-fx", "attitude", "gimbal", "alternator", "srb", "reaction-wheel", "rcs", "sas", "command-full",
            "parachute", "launch-clamp", "ablator", "resource-ops",
        ],
    },
    Milestone { id: "S3", title: "Crewed capsules and payloads: pods, EVA, fairings, bays, engine plates", items: &["crew", "eva", "deploy", "fairing", "cargo-bay", "engine-plate"] },
    Milestone {
        id: "S4",
        title: "Probes: deployable solar, lights, legs, ion, thermal, comms, science",
        items: &["solar-deploy", "light", "legs", "ion", "thermal", "comms", "science"],
    },
    Milestone { id: "S5", title: "Spaceplanes and rovers: control surfaces, jets, multi-mode engines, wheels", items: &["control-surface", "jet", "multimode", "wheels"] },
    Milestone { id: "S6", title: "Stations: docking, claw, life support, inventories", items: &["docking", "grapple", "life-support", "inventory"] },
    Milestone {
        id: "S7",
        title: "ISRU, robotics, deployed science, asteroids, fireworks",
        items: &["isru", "robotics", "deployed-science", "asteroids", "firework"],
    },
];

/// The items built by the end of milestone `index`.
pub fn built_through(index: usize) -> BTreeSet<&'static str> {
    MILESTONES[..=index].iter().flat_map(|m| m.items.iter().copied()).collect()
}

/// The first milestone by whose end every blocking need (`all` false) or
/// every need (`all` true) of the part is built. `None`: never (retired, or
/// a module nobody classified).
pub fn milestone_for(needs: &[Need], all: bool) -> Option<usize> {
    (0..MILESTONES.len()).find(|&i| {
        let built = built_through(i);
        needs.iter().filter(|n| all || n.blocking).all(|n| built.contains(n.item))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_consistent() {
        for r in ROWS {
            let _ = item(r.item);
            assert_eq!(ROWS.iter().filter(|x| x.module == r.module).count(), 1, "{} has two rows", r.module);
        }
        for i in ITEMS {
            for n in i.needs {
                let _ = item(n);
            }
            assert_eq!(ITEMS.iter().filter(|x| x.id == i.id).count(), 1, "{} is listed twice", i.id);
        }
        // Every item is built in exactly one milestone, bar the ones that
        // are never built (the third is other mods' modules, which only a
        // modded install has), and none before what it needs.
        for (index, m) in MILESTONES.iter().enumerate() {
            let built = built_through(index);
            for id in m.items {
                for n in item(id).needs {
                    assert!(built.contains(n), "{} ({id}) comes before {n}", m.id);
                }
            }
        }
        for i in ITEMS.iter().filter(|i| i.id != "none" && i.id != RETIRED && i.id != "unclassified") {
            assert_eq!(MILESTONES.iter().filter(|m| m.items.contains(&i.id)).count(), 1, "{} is in no milestone, or two", i.id);
        }
    }
}
