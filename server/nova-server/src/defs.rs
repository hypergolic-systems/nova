//! Nova's definition files: what a part is to the simulation, what the
//! resources weigh, and attach nodes extracted from KSP.
//!
//! These are Nova's own files, in TOML, kept apart from KSP's configs. The
//! server reads every `*.toml` below each definitions directory it is given
//! (`--definitions`; in an install, `GameData/Nova/Data`). A file is one of
//! six things, told apart by its top-level keys.
//!
//! # A part: `part = "<KSP part name>"`
//!
//! One part per file. `part` names the KSP part the file is the simulation
//! of, as KSP knows it (`AvailablePart.name`: a `_` in a config's `name` is
//! a `.` there). It can be one of Nova's own parts, a stock part or anyone
//! else's: the file is the same.
//!
//! ```toml
//! part = "cryoStage"
//! group = "tanks.2-5m"       # where it sits in the editor's tree
//!                            # (groups.toml, below)
//! stand_in = true            # optional: provisional values, to be replaced
//! dry_mass_kg = 350          # the part with nothing in it
//! command = true             # optional: the vessel can be controlled from it
//!
//! [[tank]]                   # the default loadout; any number; all start full
//! resource = "Liquid Hydrogen"
//! capacity_l = 2000
//! insulation = "bac"         # optional: mli (default), heavy_mli, bac, zbo
//!                            # (what each does: `catalog::tier_data`)
//!
//! [battery]
//! capacity_j = 18000
//!
//! [load]                     # constant electrical draw (avionics)
//! power_w = 30
//!
//! [generator]                # constant electrical output
//! power_w = 40
//!
//! [solar]                    # electrical output in sunlight
//! power_w = 60
//!
//! [engine]
//! thrust_n = 30000           # at full throttle
//! isp_s = 420                # vacuum
//! thrust_transform = "thrustTransform"   # optional; this is the default
//! chemistry = "srb"          # optional: the name of the propellant mixture.
//!                            # "srb" is a solid motor: staging lights it, it
//!                            # ignores the throttle and burns until it is
//!                            # empty. Any other name is a name only.
//!
//! [[engine.propellant]]      # at least one with mass
//! resource = "Liquid Hydrogen"
//! ratio = 60                 # by volume
//!
//! [fuel_cell]                # starts when a battery falls to start_below
//! power_w = 50               # of its capacity, stops at stop_above
//! waste_heat_w = 55          # at full output, for the vessel's cooling
//! start_below = 0.2
//! stop_above = 0.8
//!
//! [[fuel_cell.reactant]]
//! resource = "Liquid Hydrogen"
//! rate_l_per_s = 1.25e-5     # at full output
//!
//! [decoupler]
//! ejection_impulse_ns = 500  # optional, to each side; default 0
//!
//! [shape]                    # a procedural part: the player sets its size
//! kind = "payload"           # payload or adapter (`crate::shape`)
//! diameter_m = { min = 0.625, max = 10.0, default = 2.5 }
//! length_m = { min = 0.25, max = 20.0, default = 4.0 }
//!
//! [structure]                # required: what the part stands (architecture.md D34)
//! breaking_force_kn = 50     # stock's breakingForce, kN as KSP reads it
//! breaking_torque_knm = 50   # stock's breakingTorque, kN·m as KSP reads it
//! crash_tolerance_m_s = 6    # stock's crashTolerance: the fastest contact it survives
//! ```
//!
//! `[structure]` is every part's, all three keys above zero. A joint stands
//! at least the weaker of its two parts' strengths (KJR's rule in
//! `nova_physics::loads`, which applies PhysX's ×50 itself); a part that
//! meets something faster than its crash tolerance is destroyed. For a
//! stock or ReStock part the values are what KSP gives it, transcribed once
//! from its `PART` config (`tools/stock-census`, `transcribe-structure`),
//! KSP's default (22, 22, 9) where the config gives none.
//!
//! A `[shape]` names its kind and gives, for every dimension the kind
//! has and no other, its range and default (`min <= default <= max`,
//! finite, none below zero). The kind fixes the keys:
//!
//! - `payload`, a cylinder standing on its bottom face with a taper at each
//!   end: `diameter_m`, `length_m`, `mass_kg` (all of it; its
//!   `dry_mass_kg` is 0), and for each end (`top_`, `bottom_`)
//!   `*_taper_fraction`, the taper's length over the part's (at most 0.5),
//!   and `*_taper_end_fraction`, the end's diameter over the part's (at
//!   most 1). Its one node is `bottom`, at its origin.
//! - `adapter`, a ring: `diameter_m`. Its one node is `top`, at its origin.
//!
//! The attach nodes of a part with a shape are the shape's
//! (`shape::nodes`), whatever KSP or an extracted file says.
//!
//! What the air does with a part (`specs/design/aero.md`) comes from its
//! shape, which is KSP's model, never written here; a definition adds
//! only what a shape cannot say:
//!
//! ```toml
//! [wing]                      # a lifting panel (specs/design/aero.md AERO-10..12)
//! span_m = 4                  # root to tip, along the part's -X
//! root_chord_m = 2
//! tip_chord_m = 1
//! sweep_deg = 25              # of the quarter-chord line
//! incidence_deg = 0           # optional
//! thickness_ratio = 0.08      # unused: the wing model uses a fixed 4.8 % section
//! root_offset_m = [0, 0, 0]   # optional: the root chord's middle, part axes
//! max_load_pa = 20000         # unused: load per area it breaks at (AERO-17)
//! [wing.control]              # unused: a control surface (AERO-13)
//! chord_fraction = 0.3
//! range_deg = 15
//! flap_positions_deg = []
//! spoiler = false
//!
//! [parachute]                 # AERO-16
//! min_pressure_atm = 0.04
//! deploy_altitude_m = 1000    # above the ground or the sea beneath it
//! canopy_area_m2 = 50
//! drag_coefficient = 0.8
//! semi_deployed_fraction = 0.02
//! deploy_s = 2                # each opening: to semi-deployed, and to full
//! max_deploy_q_pa = 5000      # optional: out above this, it breaks off (AERO-17)
//! semi_animation = "semiDeploySmall"     # optional, drawing only
//! full_animation = "fullyDeploySmall"    # optional, drawing only
//! canopy_transform = "canopy"            # optional, drawing only. All three: where KSP's part has a
//!                                        # ModuleParachute its names are used instead (ReStock's differ)
//!
//! [aero]                      # unused: any part's strength (AERO-17)
//! max_force_n = 200000
//! ```
//!
//! Every length, area and coefficient is finite and above zero, except
//! that a tip chord may be zero (a pointed tip) and a root offset is any
//! point. Incidence and sweep may be zero or negative; the sweep is
//! between -80° and 80°. `semi_deployed_fraction` is above 0 and at most 1;
//! a control surface's `chord_fraction` too.
//!
//! Units are in the key names: kilograms, litres, joules, watts, newtons,
//! seconds, metres, square metres, degrees, pascals, atmospheres. Everything but `part`, `group`, `dry_mass_kg` and `[structure]` is
//! optional; a part with only those is structural.
//!
//! ## Declared, not yet simulated
//!
//! A definition says everything that is designed about a part, whether or
//! not the server acts on it yet. What it does not act on is still read
//! and checked as strictly as the rest, and kept:
//!
//! - a whole component the server does not simulate is *inert*: the part
//!   loads and flies without it ([`PartDef::inert`], by table name);
//! - an attribute of a simulated component that nothing reads yet is
//!   *unused* ([`PartDef::unused`], by path, such as `engine.gimbal`).
//!
//! Both hold the tables as written. [`INERT_COMPONENTS`] and
//! [`UNUSED_ATTRIBUTES`] list them; when the server learns one, it leaves
//! the list and nothing else about the files changes.
//!
//! A seat's engineering console (`console = "engineering"`) is read and
//! kept in [`PartDef::seats`] like the other consoles; it has no effect yet
//! (crew.md CREW-12).
//!
//! ```toml
//! # Seats, any number, in the order of their tables (a seat is addressed
//! # by its index). `console` is optional: "flight", "engineering" or
//! # "remote"; absent, a plain seat.
//! [[seat]]                   # Flight Controls (CREW-10)
//! console = "flight"
//!
//! [[seat]]                   # an Engineering Console (CREW-12)
//! console = "engineering"
//!
//! [[seat]]                   # a plain seat
//!
//! [[seat]]                   # a Remote Console (CREW-11, CMD-9)
//! console = "remote"
//! remote_command_bytes_per_s = 200   # what a pilot here generates;
//!                            # required for a remote console, refused
//!                            # on any other seat
//!
//! [tank_volume]              # unused, but checked against the [[tank]]s:
//! volume_l = 2000            # what the part holds, however it is divided.
//! max_rate_l_per_s = 1000    # Pipe capacity in and out, shared by the
//!                            # tanks in proportion to their capacity.
//! holds = ["Solid Propellant"]   # optional: the only resources it may be
//!                            # configured to hold; absent, any fluid.
//! fixed_contents = true      # optional: the part is built for what its
//!                            # [[tank]]s list (a monopropellant or xenon
//!                            # tank, a solid motor's grain). In the editor
//!                            # it holds that from the start, full, and is
//!                            # never loaded for an engine. Absent: a tank
//!                            # the player fills. It joins a craft empty
//!                            # and is loaded for the first engine
//!                            # connected to it; its [[tank]]s are then
//!                            # only what a fixture craft's tank holds.
//! # Σ capacity_l × (1 + the insulation's volume penalty) ≤ volume_l:
//! # heavy_mli and bac take 5 % of a tank, zbo 10 %.
//!
//! [battery]
//! capacity_j = 18000
//! max_rate_w = 100           # optional: charge and discharge limit
//!
//! [load]
//! power_w = 30
//! test_power_w = 1000        # optional: a load the player switches in flight
//!
//! [solar]
//! power_w = 60
//! tracking = true            # it turns about an axis to face the sun
//! sun_transform = "suncatcher"   # what must see the sun
//! deploy_animation = "solarpanels"   # optional: it unfolds (KSP times it),
//! retractable = false        # and may not fold again (default true)
//!
//! [light]
//! power_w = 50               # drawn all the time
//!
//! [engine]
//! class = "booster"          # unused: booster, sustainer or vacuum
//! [engine.gimbal]            # control.md: the nozzle swings
//! range_deg = 3
//! transform = "Gimbal"       # optional
//!
//! [fuel_cell]
//! manifold_l = 1.466         # optional: reactants held inside, both together,
//! manifold_refill_l_per_s = 0.1466   # and how fast the tanks refill them
//!
//! [decoupler]
//! explosive_node = "top"     # the face that lets go: top (default), bottom,
//!                            # or srf (where it is surface-attached). The
//!                            # joint with whatever is attached there is
//!                            # the one staging cuts.
//! [[decoupler.crossfeed]]    # unused: resources allowed across it
//! resource = "RP-1"
//! direction = "up"           # optional: up, or both (default)
//!
//! [rtg]                      # in place of [generator]: a generator whose
//! power_w = 125              # output decays, and its heat (thermal.md)
//! half_life_days = 32032
//! thermal_output_w = 2000
//! max_operating_temp_c = 525
//! thermal_mass_j_per_k = 2000
//! max_heat_out_w = 3000
//! vacuum_rejection_w = 1800
//! atm_rejection_w = 2200
//!
//! [radiator]                 # takes heat off the vessel's heat bus (thermal.md)
//! vacuum_cooling_w = 1500
//! atm_cooling_w = 2100
//! power_per_cooling_w = 0.01     # watts of electricity per watt rejected
//! deploy_animation = "Deploy"    # it unfolds; or, for a fixed one,
//! # faces = 1                    # 1: a flat panel, rejecting from its outward
//!                                # face; 2: a fin with two broad faces
//!
//! [evaporator]               # boils coolant overboard to cool the loop
//! cooling_w = 25000          # (thermal.md THERM-8); no power
//!
//! [probe]                    # a store of commands (command.md); sas_level unused;
//!                            # only on a probe core: `command = true`, no seats (CMD-1)
//! sas_level = 2
//! command_capacity_bytes = 2000
//! command_decay_bytes_per_s = 0.1667
//! command_receive_bytes_per_s = 100
//! input_cost_bytes_per_s = 50   # a whole throttle change costs this many bytes
//!
//! [data_storage]             # where science files are kept (science.md)
//! capacity_bytes = 102400
//!
//! [thermometer]              # the atmospheric profile (science.md); draws while on
//! power_w = 10
//!
//! [reaction_wheel]           # control.md
//! pitch_torque_nm = 5000
//! yaw_torque_nm = 5000
//! roll_torque_nm = 5000
//! power_w = 250              # with one axis at full torque
//!
//! [rcs]                      # control.md
//! thrust_n = 1000            # per nozzle, vacuum
//! isp_s = 230
//! thruster_transform = "RCSthruster"
//! [[rcs.propellant]]
//! resource = "Hydrazine"
//! ratio = 1
//!
//! # Inert components, each one table:
//!
//! [[rcs.propellant]]
//! resource = "Hydrazine"
//! ratio = 1
//!
//! [ion_engine]               # thrust_n, isp_s, class, [[ion_engine.propellant]],
//! ...                        # power and heat: see `IonEngineDoc`
//!
//! [antenna]
//! tx_power_w = 5
//! gain = 1
//! max_rate_bps = 50          # between two of these at ref_distance_m
//! ref_distance_m = 1000
//! deploy_animation = "antenna"   # optional
//!
//! [docking_port]
//! node_type = "size1"
//! node_transform = "dockingNode"     # optional
//! reference_node = "top"             # optional
//! control_transform = "controlNode"  # optional
//! undock_impulse_ns = 150            # optional, to each side
//!
//! [mystery_goo]
//! capacity = 3
//! deploy_animation = "Deploy"
//! allowed_samples = ["mystery-goo-prime", "mystery-goo-dark"]
//! initial_samples = ["mystery-goo-prime", "mystery-goo-prime", "mystery-goo-dark"]
//!
//! [landing_leg]
//! deploy_animation = "Deploy"
//! motor_power_w = 30
//! deploy_s = 2                   # the whole way, unloaded, at full power
//! lift_n = 40000                 # the load along the leg its motor stalls at
//! travel_m = 0.75                # how far its strut can be pushed in
//! preload_n = 30000              # the load its spring is held in at
//! spring_n_per_m = 60000
//! damping_in_n_s_per_m = 6000    # as the strut goes in, and comes out
//! damping_out_n_s_per_m = 90000
//! strength_n = 120000            # the most it bears along its axis
//! stop_m = 0.05                  # how far its stop gives before it breaks
//!
//! [effects]                  # the engine's plume, for Waterfall
//! waterfall_template = "waterfall-kerolox-sustainer-1"
//! waterfall_module_id = "novaSkipperFX"              # optional
//! waterfall_controllers = ["atmosphereDepth", "random"]   # optional
//! ```
//!
//! # Resources: `[[resource]]`
//!
//! ```toml
//! [[resource]]
//! name = "Liquid Hydrogen"
//! abbreviation = "LH2"       # optional
//! density_kg_per_l = 0.07    # 0 for electric charge and heat, which are joules
//! boiloff_per_day = 0.03     # optional: fraction of capacity a day (86 400 s)
//!                            # under plain insulation, uncooled. Or, not
//!                            # both, `boiloff_per_s`.
//! boiling_point_k = 20.3     # optional: what a cryocooler works against, and
//! latent_heat_j_per_kg = 446000  # what the heat leaking in boils off. With both
//!                            # a tank can run a cooler; without, it cannot.
//! fluid = true               # optional: a tank that takes any fluid can be
//!                            # loaded with it. Default: true for whatever
//!                            # has density. False for a solid propellant,
//!                            # which only a tank built for it (`holds`) holds.
//! # Optional, for one resource of all the files: it is the coolant, and
//! # what is aboard a vessel is its heat bus's store (thermal.md THERM-7).
//! # No engine, RCS or fuel cell can burn it.
//! coolant = { specific_heat_j_per_kg_k = 4700, swing_k = 40, evaporation_j_per_kg = 1200000 }
//! ```
//!
//! # A kerbal: `[kerbal]`
//!
//! What every kerbal is, in one file for all the definitions
//! (`Crew/kerbal.toml`; specs/design/crew.md CREW-16):
//!
//! ```toml
//! [kerbal]
//! mass_kg = 45               # a kerbal in a suit; each seated kerbal adds
//!                            # it to their part
//! ```
//!
//! What a kerbal carries (EVA kit, jetpack, parachute) is not here: it
//! adds nothing. A second file with `[kerbal]` is a problem; with none,
//! kerbals weigh nothing and the catalogue warns
//! ([`crate::catalog::Catalog::warnings`]).
//!
//! # Groups: `[[category]]`
//!
//! The editor's tree of parts, in one file for all the definitions
//! (`Parts/groups.toml`): categories, each with sections, each with
//! subsections where it needs them, in the order they are shown.
//!
//! ```toml
//! [[category]]
//! key = "propulsion"
//! title = "Propulsion"
//!
//! [[category.section]]
//! key = "vacuum"
//! title = "Vacuum"
//!
//! [[category.section.subsection]]   # optional
//! key = "hydrolox"
//! title = "Hydrolox"
//! ```
//!
//! A key is lower-case letters, digits and `-`, and is not shared by two
//! nodes of the same parent. A part's `group` is the path of keys joined
//! by `.`: a section that has no subsections (`avionics.communication`), or
//! a subsection (`propulsion.vacuum.hydrolox`). Naming a category, a
//! section that has subsections, or anything not declared is a problem; so
//! is a second file of groups. With no file of groups, or one that is
//! wrong, that is the one problem: the parts' groups are not checked
//! against a tree that is not there.
//!
//! # Bodies: `body = "<KSP body name>"`
//!
//! One body per file (`Bodies/<body>.toml`): its air. Each body's
//! atmosphere is Nova's design, the server's alone (stock's, transcribed
//! once from a running KSP); KSP's own is never read. A body KSP reports
//! with no file has no air, for the server and every client.
//!
//! ```toml
//! body = "Kerbin"                 # the body as KSP names it (CelestialBody.bodyName)
//!
//! [atmosphere]
//! depth_m = 70000                 # the top, above the body's radius: no air at or above it
//! molar_mass_kg_per_mol = 0.0289644
//! adiabatic_index = 1.4           # the gas's ratio of specific heats, cp/cv
//! # Curves against altitude above the body's radius, as KSP's FloatCurve keys:
//! # between two keys the cubic Hermite through both values, with the left
//! # key's out-tangent and the right key's in-tangent (Unity's AnimationCurve);
//! # below the first key the first value, above the last the last.
//! pressure = [
//!   { altitude_m = 0, pa = 101325, in_pa_per_m = 0, out_pa_per_m = -15.01631 },
//!   # ...
//! ]
//! temperature = [
//!   { altitude_m = 0, k = 288.15, in_k_per_m = 0, out_k_per_m = -0.008125 },
//!   # ...
//! ]
//! ```
//!
//! `[atmosphere]` is the only table and is required. `depth_m` and
//! `molar_mass_kg_per_mol` are above 0, `adiabatic_index` above 1. Each
//! curve has at least two keys, the first at altitude 0, altitudes strictly
//! increasing and none above `depth_m`; every number is finite, no
//! pressure is below 0 and no temperature at or below 0. Density and the
//! speed of sound follow from the ideal gas law (`nova_sim::Atmosphere`).
//! A file naming a body KSP's report does not have is a warning, and the
//! game goes on; a body defined in two files is a problem.
//!
//! # Attach nodes: `[[attach_nodes]]`
//!
//! Generated, not written by hand (`just extract-attach-nodes`): what KSP's
//! part loader made of each part's nodes, for running with no KSP. A
//! connected KSP reports its own and those replace these.
//!
//! ```toml
//! [[attach_nodes]]
//! part = "fuelTank"
//! nodes = [
//!   { id = "top", kind = "stack", position = [0.0, 0.9375, 0.0], orientation = [0.0, 1.0, 0.0], size = 1 },
//! ]
//! surface = { position = [0.625, 0.0, 0.0], orientation = [1.0, 0.0, 0.0], size = 1 }
//!
//! [[attach_nodes.variant]]   # only variants that move a node
//! name = "Orange"
//! nodes = [ ... ]            # the whole list, in the same order
//! ```
//!
//! # Strictness
//!
//! Every file is read strictly: an unknown key, a missing or impossible
//! number, a resource nobody defines, a part or resource defined twice.
//! Each is a *problem* naming the file, line and column; the definition is
//! not used, and no game starts until it is fixed. A typo must not silently
//! make a tank that holds nothing.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

use serde::Deserialize;
use toml::Spanned;

use crate::catalog::{
    AttachNode, Console, CoolantDef, GimbalDef, RcsDef, WheelDef, DecouplerDef, EngineDef, FuelCellDef, GroupNode, NodeKind, PartDef, Propellant, ResourceDef, SeatDef, StructureDef, TankDef, TankVolumeDef,
    TIER_BAC, TIER_HEAVY_MLI, TIER_MLI, TIER_ZBO,
};
use crate::shape::ShapeDef;
use crate::thermal::Faces;

/// Components a definition can declare that the server does not simulate
/// yet. A part carrying one loads with it inert ([`PartDef::inert`]).
pub const INERT_COMPONENTS: &[&str] = &[
    "ion_engine",
    "docking_port",
    "mystery_goo",
    "effects",
];

/// Attributes that are read and checked but that nothing acts on yet
/// ([`PartDef::unused`]).
pub const UNUSED_ATTRIBUTES: &[&str] = &[
    "tank_volume",
    "engine.class",
    "decoupler.crossfeed",
    "wing.thickness_ratio",
    "wing.max_load_pa",
    "wing.control",
    "aero.max_force_n",
];

/// What a set of tanks takes of a tank volume, litres: each tank's
/// capacity and its insulation's share on top. The one rule for whether a
/// loadout fits, for a definition's default loadout and for a loadout a
/// craft is given in the editor: `tank_footprint(tanks) <= volume +
/// FOOTPRINT_SLACK`.
pub fn tank_footprint(tanks: &[TankDef]) -> f64 {
    tanks.iter().map(|t| t.capacity * (1.0 + insulation_volume_penalty(t.tier))).sum()
}

/// Litres by which a footprint may exceed its volume: rounding.
pub const FOOTPRINT_SLACK: f64 = 1e-6;

/// Fraction of a tank's capacity its insulation takes up
/// (`legacy/Nova.Core/Components/Propulsion/InsulationTier.cs`).
pub fn insulation_volume_penalty(tier: i32) -> f64 {
    crate::catalog::tier_data(tier).penalty
}

/// The length of the day `boiloff_per_day` is a fraction per, seconds.
pub const SECONDS_PER_DAY: f64 = 86_400.0;

/// One definition file as read.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceFile {
    /// For messages: the path as the user would recognise it.
    pub path: String,
    pub text: String,
}

/// A part's attach nodes as KSP compiled them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeSet {
    /// Stack and dock nodes, in the order of KSP's `Part.attachNodes`.
    pub nodes: Vec<AttachNode>,
    pub surface: Option<AttachNode>,
    /// For each variant that moves a node: the whole list under it.
    pub variants: BTreeMap<String, Vec<AttachNode>>,
    /// The prefab's bounding box, `(min, max)` in the part's axes, metres:
    /// what KSP reports (nothing extracted carries it).
    pub bounds: Option<([f64; 3], [f64; 3])>,
}

#[derive(Debug, Default)]
pub struct Definitions {
    pub resources: Vec<ResourceDef>,
    /// Sound part definitions, one per part name, without what KSP knows
    /// (title, attach nodes).
    pub parts: Vec<PartDef>,
    /// Extracted attach nodes, by KSP part name.
    pub attach_nodes: BTreeMap<String, NodeSet>,
    /// The editor's tree of parts: the categories, in the order declared.
    pub groups: Vec<GroupNode>,
    /// Sound body files, one per body.
    pub bodies: Vec<BodyDef>,
    /// What a kerbal weighs, kg: `None` when no file says.
    pub kerbal_mass_kg: Option<f64>,
    /// What is wrong, each naming its file and place. See the module
    /// documentation.
    pub problems: Vec<String>,
}

/// A body's air, from its file (`Bodies/<body>.toml`).
#[derive(Clone, Debug, PartialEq)]
pub struct BodyDef {
    /// KSP's name for the body (`CelestialBody.bodyName`).
    pub name: String,
    pub atmosphere: nova_sim::Atmosphere,
    /// The file, for messages.
    pub file: String,
}

// ---- The files, as written ---------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PartDoc {
    part: Spanned<String>,
    #[serde(default)]
    stand_in: bool,
    dry_mass_kg: Spanned<f64>,
    group: Spanned<String>,
    #[serde(default)]
    command: bool,
    #[serde(default)]
    seat: Vec<Spanned<SeatDoc>>,
    tank_volume: Option<Spanned<TankVolumeDoc>>,
    #[serde(default)]
    tank: Vec<TankDoc>,
    battery: Option<BatteryDoc>,
    load: Option<LoadDoc>,
    generator: Option<Spanned<PowerDoc>>,
    solar: Option<SolarDoc>,
    engine: Option<Spanned<EngineDoc>>,
    fuel_cell: Option<Spanned<FuelCellDoc>>,
    decoupler: Option<DecouplerDoc>,
    rtg: Option<Spanned<RtgDoc>>,
    // Inert components: read and checked, not simulated.
    probe: Option<Spanned<ProbeDoc>>,
    reaction_wheel: Option<Spanned<ReactionWheelDoc>>,
    rcs: Option<Spanned<RcsDoc>>,
    ion_engine: Option<Spanned<IonEngineDoc>>,
    antenna: Option<Spanned<AntennaDoc>>,
    docking_port: Option<Spanned<DockingPortDoc>>,
    data_storage: Option<Spanned<DataStorageDoc>>,
    light: Option<Spanned<PlainPowerDoc>>,
    thermometer: Option<Spanned<PlainPowerDoc>>,
    mystery_goo: Option<Spanned<MysteryGooDoc>>,
    landing_leg: Option<Spanned<LandingLegDoc>>,
    radiator: Option<Spanned<RadiatorDoc>>,
    evaporator: Option<Spanned<EvaporatorDoc>>,
    effects: Option<Spanned<EffectsDoc>>,
    shape: Option<Spanned<ShapeDoc>>,
    wing: Option<WingDoc>,
    parachute: Option<ParachuteDoc>,
    aero: Option<AeroDoc>,
    structure: StructureDoc,
}

/// `[structure]`: what the part stands (architecture.md D34).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StructureDoc {
    breaking_force_kn: Spanned<f64>,
    breaking_torque_knm: Spanned<f64>,
    crash_tolerance_m_s: Spanned<f64>,
}

/// `[wing]`: a lifting panel's planform (aero.md AERO-10).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WingDoc {
    span_m: Spanned<f64>,
    root_chord_m: Spanned<f64>,
    tip_chord_m: Spanned<f64>,
    sweep_deg: Spanned<f64>,
    incidence_deg: Option<Spanned<f64>>,
    thickness_ratio: Spanned<f64>,
    root_offset_m: Option<Spanned<[f64; 3]>>,
    max_load_pa: Option<Spanned<f64>>,
    control: Option<WingControlDoc>,
}

/// `[wing.control]`: the moving share of a panel (AERO-13).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WingControlDoc {
    chord_fraction: Spanned<f64>,
    range_deg: Spanned<f64>,
    #[serde(default)]
    flap_positions_deg: Vec<Spanned<f64>>,
    #[serde(default)]
    #[allow(dead_code)]
    spoiler: bool,
}

/// `[parachute]` (AERO-16).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParachuteDoc {
    min_pressure_atm: Spanned<f64>,
    deploy_altitude_m: Spanned<f64>,
    canopy_area_m2: Spanned<f64>,
    drag_coefficient: Spanned<f64>,
    semi_deployed_fraction: Spanned<f64>,
    deploy_s: Spanned<f64>,
    max_deploy_q_pa: Option<Spanned<f64>>,
    semi_animation: Option<Spanned<String>>,
    full_animation: Option<Spanned<String>>,
    canopy_transform: Option<Spanned<String>>,
}

/// `[aero]`: what any part stands of the air (AERO-17).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AeroDoc {
    max_force_n: Spanned<f64>,
}

/// `[shape]`: every dimension any kind has, each optional here; the kind
/// says which must be present and which may not be.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShapeDoc {
    kind: ShapeKindDoc,
    diameter_m: Option<Spanned<DimDoc>>,
    length_m: Option<Spanned<DimDoc>>,
    top_taper_fraction: Option<Spanned<DimDoc>>,
    top_taper_end_fraction: Option<Spanned<DimDoc>>,
    bottom_taper_fraction: Option<Spanned<DimDoc>>,
    bottom_taper_end_fraction: Option<Spanned<DimDoc>>,
    mass_kg: Option<Spanned<DimDoc>>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum ShapeKindDoc {
    Payload,
    Adapter,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DimDoc {
    min: f64,
    max: f64,
    default: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TankVolumeDoc {
    volume_l: Spanned<f64>,
    max_rate_l_per_s: Spanned<f64>,
    holds: Option<Vec<Spanned<String>>>,
    fixed_contents: Option<Spanned<bool>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TankDoc {
    resource: Spanned<String>,
    capacity_l: Spanned<f64>,
    #[serde(default)]
    insulation: Insulation,
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Insulation {
    #[default]
    Mli,
    HeavyMli,
    Bac,
    Zbo,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatteryDoc {
    capacity_j: Spanned<f64>,
    max_rate_w: Option<Spanned<f64>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PowerDoc {
    power_w: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoadDoc {
    power_w: Spanned<f64>,
    test_power_w: Option<Spanned<f64>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SolarDoc {
    power_w: Spanned<f64>,
    #[allow(dead_code)]
    tracking: Option<bool>,
    #[allow(dead_code)]
    sun_transform: Option<String>,
    deploy_animation: Option<String>,
    retractable: Option<Spanned<bool>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EngineDoc {
    thrust_n: Spanned<f64>,
    isp_s: Spanned<f64>,
    thrust_transform: Option<String>,
    #[allow(dead_code)]
    class: Option<EngineClass>,
    chemistry: Option<String>,
    gimbal: Option<GimbalDoc>,
    #[serde(default)]
    propellant: Vec<PropellantDoc>,
}

/// What an engine is for, as the part list shows it. The old design's
/// `engineClass`; ion engines were `Ionic`.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum EngineClass {
    Booster,
    Sustainer,
    Vacuum,
    Ionic,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GimbalDoc {
    range_deg: Spanned<f64>,
    transform: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PropellantDoc {
    resource: Spanned<String>,
    ratio: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FuelCellDoc {
    power_w: Spanned<f64>,
    waste_heat_w: Spanned<f64>,
    start_below: Spanned<f64>,
    stop_above: Spanned<f64>,
    manifold_l: Option<Spanned<f64>>,
    manifold_refill_l_per_s: Option<Spanned<f64>>,
    #[serde(default)]
    reactant: Vec<ReactantDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReactantDoc {
    resource: Spanned<String>,
    rate_l_per_s: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecouplerDoc {
    ejection_impulse_ns: Option<Spanned<f64>>,
    explosive_node: Option<ExplosiveNode>,
    #[serde(default)]
    crossfeed: Vec<CrossfeedDoc>,
}

/// Which of a decoupler's joints goes: stock's `explosiveNodeID`.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum ExplosiveNode {
    Top,
    Bottom,
    Srf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CrossfeedDoc {
    resource: Spanned<String>,
    #[allow(dead_code)]
    direction: Option<CrossfeedDirection>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum CrossfeedDirection {
    Up,
    Both,
}

// The components below are not simulated. Their numbers are checked as a
// whole (`Place::declared`): every one finite and not negative.

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct RtgDoc {
    /// Electrical output when new. This much is simulated.
    power_w: f64,
    half_life_days: f64,
    /// Decay heat when new.
    thermal_output_w: f64,
    max_operating_temp_c: f64,
    thermal_mass_j_per_k: f64,
    /// Conduction limit from the device to the vessel's heat bus.
    max_heat_out_w: f64,
    /// Passive rejection when hot, in vacuum and at one atmosphere.
    vacuum_rejection_w: f64,
    atm_rejection_w: f64,
}

/// A seat of a crewed part.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeatDoc {
    console: Option<Spanned<String>>,
    remote_command_bytes_per_s: Option<Spanned<f64>>,
}

/// An uncrewed core: SAS, and control inputs paid for from a ledger of
/// stored commands that a link refills.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct ProbeDoc {
    sas_level: i64,
    command_capacity_bytes: f64,
    command_decay_bytes_per_s: f64,
    command_receive_bytes_per_s: f64,
    /// Per unit of control input magnitude.
    input_cost_bytes_per_s: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReactionWheelDoc {
    pitch_torque_nm: f64,
    yaw_torque_nm: f64,
    roll_torque_nm: f64,
    /// Electrical draw with one axis at full torque.
    power_w: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RcsDoc {
    /// Per nozzle, vacuum.
    thrust_n: Spanned<f64>,
    isp_s: Spanned<f64>,
    thruster_transform: Option<String>,
    #[serde(default)]
    propellant: Vec<PropellantDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct IonEngineDoc {
    thrust_n: f64,
    isp_s: f64,
    class: Option<EngineClass>,
    chemistry: Option<String>,
    /// Electrical input at full throttle.
    rated_power_w: f64,
    /// Fraction of it that becomes thrust power; the rest is heat.
    jet_efficiency: f64,
    thermal_mass_j_per_k: f64,
    ambient_k: f64,
    /// It trips above this.
    max_operating_temp_k: f64,
    max_heat_rejection_w: f64,
    /// It trips when propellant supply falls this far short of demand.
    trip_propellant_shortfall: f64,
    #[serde(default)]
    propellant: Vec<PropellantDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AntennaDoc {
    tx_power_w: Spanned<f64>,
    gain: Spanned<f64>,
    /// Bits per second between two of these `ref_distance_m` apart.
    max_rate_bps: Spanned<f64>,
    ref_distance_m: Spanned<f64>,
    deploy_animation: Option<String>,
    retractable: Option<Spanned<bool>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DockingPortDoc {
    node_type: String,
    node_transform: Option<String>,
    reference_node: Option<String>,
    control_transform: Option<String>,
    undock_impulse_ns: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DataStorageDoc {
    capacity_bytes: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct PlainPowerDoc {
    power_w: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct MysteryGooDoc {
    capacity: i64,
    deploy_animation: Option<String>,
    #[serde(default)]
    allowed_samples: Vec<String>,
    #[serde(default)]
    initial_samples: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LandingLegDoc {
    deploy_animation: String,
    motor_power_w: Spanned<f64>,
    deploy_s: Spanned<f64>,
    lift_n: Spanned<f64>,
    travel_m: Spanned<f64>,
    preload_n: Spanned<f64>,
    spring_n_per_m: Spanned<f64>,
    damping_in_n_s_per_m: Spanned<f64>,
    damping_out_n_s_per_m: Spanned<f64>,
    strength_n: Spanned<f64>,
    stop_m: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct RadiatorDoc {
    vacuum_cooling_w: f64,
    atm_cooling_w: f64,
    /// Watts of electricity per watt rejected.
    power_per_cooling_w: f64,
    deploy_animation: Option<String>,
    /// How many of a fixed radiator's sides reject heat.
    faces: Option<Spanned<i64>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvaporatorDoc {
    cooling_w: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct EffectsDoc {
    /// The Waterfall plume template the part's engine uses.
    waterfall_template: String,
    waterfall_module_id: Option<String>,
    /// Stock Waterfall controllers the template reads, by name.
    #[serde(default)]
    waterfall_controllers: Vec<String>,
}

/// The file of groups.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupsDoc {
    category: Vec<CategoryDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CategoryDoc {
    key: Spanned<String>,
    title: Spanned<String>,
    #[serde(default)]
    section: Vec<SectionDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SectionDoc {
    key: Spanned<String>,
    title: Spanned<String>,
    #[serde(default)]
    subsection: Vec<SubsectionDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubsectionDoc {
    key: Spanned<String>,
    title: Spanned<String>,
}

/// A body file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BodyDoc {
    body: Spanned<String>,
    atmosphere: Option<AtmosphereDoc>,
}

/// The file that says what a kerbal is.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CrewDoc {
    kerbal: KerbalDoc,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AtmosphereDoc {
    depth_m: Spanned<f64>,
    molar_mass_kg_per_mol: Spanned<f64>,
    adiabatic_index: Spanned<f64>,
    pressure: Spanned<Vec<PressureKeyDoc>>,
    temperature: Spanned<Vec<TemperatureKeyDoc>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PressureKeyDoc {
    altitude_m: Spanned<f64>,
    pa: Spanned<f64>,
    in_pa_per_m: Spanned<f64>,
    out_pa_per_m: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TemperatureKeyDoc {
    altitude_m: Spanned<f64>,
    k: Spanned<f64>,
    in_k_per_m: Spanned<f64>,
    out_k_per_m: Spanned<f64>,
}

/// One key of a curve as written: altitude, value, in- and out-tangent.
type CurveKeyDoc<'a> = [&'a Spanned<f64>; 4];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KerbalDoc {
    mass_kg: Spanned<f64>,
}

/// A file of resources and extracted attach nodes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DataDoc {
    #[serde(default)]
    resource: Vec<ResourceDoc>,
    #[serde(default)]
    attach_nodes: Vec<NodesDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourceDoc {
    name: Spanned<String>,
    abbreviation: Option<Spanned<String>>,
    density_kg_per_l: Spanned<f64>,
    boiloff_per_s: Option<Spanned<f64>>,
    boiloff_per_day: Option<Spanned<f64>>,
    boiling_point_k: Option<Spanned<f64>>,
    latent_heat_j_per_kg: Option<Spanned<f64>>,
    fluid: Option<Spanned<bool>>,
    coolant: Option<Spanned<CoolantDoc>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CoolantDoc {
    specific_heat_j_per_kg_k: Spanned<f64>,
    /// Kelvin between cold and warm.
    swing_k: Spanned<f64>,
    evaporation_j_per_kg: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NodesDoc {
    part: Spanned<String>,
    #[serde(default)]
    nodes: Vec<Spanned<NodeDoc>>,
    surface: Option<Spanned<NodeDoc>>,
    #[serde(default)]
    variant: Vec<VariantDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VariantDoc {
    name: Spanned<String>,
    nodes: Vec<Spanned<NodeDoc>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NodeDoc {
    /// Required for a stack or dock node; a surface node is `srfAttach`.
    id: Option<String>,
    kind: Option<KindDoc>,
    position: [f64; 3],
    orientation: [f64; 3],
    size: i32,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum KindDoc {
    Stack,
    Dock,
}

// ---- Reading -----------------------------------------------------------------

/// The id KSP gives a part's surface-attach node.
pub const SURFACE_NODE_ID: &str = "srfAttach";

/// An attach node from its parts. KSP holds these as 32-bit floats; they
/// are snapped to that, so that a node is the same number whether it came
/// from a file or from KSP.
pub fn attach_node(id: &str, kind: NodeKind, position: [f64; 3], orientation: [f64; 3], size: i32) -> AttachNode {
    let snap = |v: [f64; 3]| v.map(|x| x as f32 as f64);
    AttachNode { id: id.to_string(), kind, position: snap(position), orientation: snap(orientation), size }
}

/// Where in a file something is, for messages.
struct Place<'a> {
    file: &'a SourceFile,
}

impl Place<'_> {
    /// `path:line:column` of a byte offset.
    fn at(&self, offset: usize) -> String {
        let text = &self.file.text;
        let offset = offset.min(text.len());
        let before = &text.as_bytes()[..offset];
        let line = before.iter().filter(|b| **b == b'\n').count() + 1;
        let line_start = before.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let column = text[line_start..offset].chars().count() + 1;
        format!("{}:{line}:{column}", self.file.path)
    }

    fn problem(&self, span: Range<usize>, what: impl std::fmt::Display) -> String {
        format!("{}: {what}", self.at(span.start))
    }

    fn finite_at_least(&self, value: &Spanned<f64>, min: f64, key: &str) -> Result<f64, String> {
        let x = *value.get_ref();
        if x.is_finite() && x >= min {
            Ok(x)
        } else {
            Err(self.problem(value.span(), format!("`{key} = {x}` is not a number of at least {min}")))
        }
    }

    fn positive(&self, value: &Spanned<f64>, key: &str) -> Result<f64, String> {
        let x = *value.get_ref();
        if x.is_finite() && x > 0.0 {
            Ok(x)
        } else {
            Err(self.problem(value.span(), format!("`{key} = {x}` is not a number above zero")))
        }
    }

    fn finite(&self, value: &Spanned<f64>, key: &str) -> Result<f64, String> {
        let x = *value.get_ref();
        if x.is_finite() {
            Ok(x)
        } else {
            Err(self.problem(value.span(), format!("`{key} = {x}` is not a finite number")))
        }
    }

    /// A share: above 0 and at most 1.
    fn fraction(&self, value: &Spanned<f64>, key: &str) -> Result<f64, String> {
        let x = *value.get_ref();
        if x > 0.0 && x <= 1.0 {
            Ok(x)
        } else {
            Err(self.problem(value.span(), format!("`{key} = {x}` is not a number above 0 and at most 1")))
        }
    }

    fn name(&self, value: &Spanned<String>, key: &str) -> Result<String, String> {
        let name = value.get_ref();
        if name.is_empty() || name.trim() != name {
            return Err(self.problem(value.span(), format!("`{key} = {name:?}` is not a name")));
        }
        Ok(name.clone())
    }

    fn toml(&self, e: &toml::de::Error) -> String {
        let at = e.span().map_or_else(|| self.file.path.clone(), |s| self.at(s.start));
        format!("{at}: {}", e.message())
    }
}

fn tier(insulation: Insulation) -> i32 {
    match insulation {
        Insulation::Mli => TIER_MLI,
        Insulation::HeavyMli => TIER_HEAVY_MLI,
        Insulation::Bac => TIER_BAC,
        Insulation::Zbo => TIER_ZBO,
    }
}

/// What is wrong with a number in a declared table, if anything: every
/// number below `value` is to be finite and not negative.
fn bad_number(path: &str, value: &toml::Value) -> Option<String> {
    match value {
        toml::Value::Float(x) if !(x.is_finite() && *x >= 0.0) => Some(format!("`{path} = {x}` is not a number of at least 0")),
        toml::Value::Integer(x) if *x < 0 => Some(format!("`{path} = {x}` is not a number of at least 0")),
        toml::Value::Table(t) => t.iter().find_map(|(k, v)| bad_number(&format!("{path}.{k}"), v)),
        toml::Value::Array(a) => a.iter().find_map(|v| bad_number(path, v)),
        _ => None,
    }
}

/// The value at a dotted path of a file's table.
fn at_path<'a>(raw: &'a toml::Table, path: &str) -> Option<&'a toml::Value> {
    let mut pieces = path.split('.');
    let mut value = raw.get(pieces.next()?)?;
    for piece in pieces {
        value = value.as_table()?.get(piece)?;
    }
    Some(value)
}

/// What a litre of a coolant of `density` kg/L does with heat.
fn coolant(place: &Place, doc: &Spanned<CoolantDoc>, density: f64) -> Result<CoolantDef, String> {
    let c = doc.get_ref();
    let specific_heat = place.positive(&c.specific_heat_j_per_kg_k, "specific_heat_j_per_kg_k")?;
    let swing = place.positive(&c.swing_k, "swing_k")?;
    let evaporation = place.positive(&c.evaporation_j_per_kg, "evaporation_j_per_kg")?;
    let def = CoolantDef { held_j_per_l: density * specific_heat * swing, evaporation_j_per_l: density * evaporation };
    // No density, or figures whose product is no number.
    if [def.held_j_per_l, def.evaporation_j_per_l].iter().any(|j| !(j.is_finite() && *j > 0.0)) {
        return Err(place.problem(doc.span(), "a litre of the coolant has to hold some heat: its density and its figures give none, or no number"));
    }
    Ok(def)
}

/// A part file, checked. `resources` are the ones defined; `raw` is the
/// file as a table, for what is kept as written.
fn part(
    place: &Place,
    doc: PartDoc,
    raw: &toml::Table,
    resources: &BTreeMap<String, ResourceDef>,
    groups: Option<&BTreeMap<String, GroupKind>>,
) -> Result<PartDef, String> {
    let known = |name: &Spanned<String>| -> Result<&ResourceDef, String> {
        resources
            .get(name.get_ref())
            .ok_or_else(|| place.problem(name.span(), format!("resource {:?} is not defined by any [[resource]]", name.get_ref())))
    };
    let mut def = PartDef {
        name: place.name(&doc.part, "part")?,
        file: place.file.path.clone(),
        stand_in: doc.stand_in,
        dry_mass: place.finite_at_least(&doc.dry_mass_kg, 0.0, "dry_mass_kg")?,
        group: group_of(place, &doc.group, groups)?,
        command: doc.command,
        ..Default::default()
    };
    let structure = &doc.structure;
    def.structure = StructureDef {
        breaking_force_kn: place.positive(&structure.breaking_force_kn, "breaking_force_kn")?,
        breaking_torque_knm: place.positive(&structure.breaking_torque_knm, "breaking_torque_knm")?,
        crash_tolerance_m_s: place.positive(&structure.crash_tolerance_m_s, "crash_tolerance_m_s")?,
    };
    // What the server will show until KSP's config gives a title.
    def.title = def.name.clone();
    for (i, seat) in doc.seat.iter().enumerate() {
        if i == MAX_SEATS {
            return Err(place.problem(seat.span(), format!("a part has at most {MAX_SEATS} seats")));
        }
        def.seats.push(seat_def(place, seat)?);
    }
    for tank in &doc.tank {
        def.tanks.push(TankDef::full(
            known(&tank.resource)?.name.clone(),
            place.finite_at_least(&tank.capacity_l, 0.0, "capacity_l")?,
            tier(tank.insulation),
        ));
    }
    if let Some(volume) = &doc.tank_volume {
        let span = volume.span();
        let volume = volume.get_ref();
        let mut holds = Vec::new();
        for name in volume.holds.iter().flatten() {
            holds.push(known(name)?.name.clone());
        }
        let total = place.positive(&volume.volume_l, "volume_l")?;
        let footprint = tank_footprint(&def.tanks);
        if footprint > total + FOOTPRINT_SLACK {
            return Err(place.problem(
                span,
                format!("the tanks and their insulation take {footprint} L, more than the tank volume's {total} L"),
            ));
        }
        if volume.holds.is_some() {
            if let Some(tank) = doc.tank.iter().find(|t| !holds.contains(t.resource.get_ref())) {
                return Err(place.problem(tank.resource.span(), format!("the tank volume does not hold {:?}", tank.resource.get_ref())));
            }
        }
        let fixed_contents = volume.fixed_contents.as_ref().is_some_and(|f| *f.get_ref());
        if let (true, Some(fixed), true) = (fixed_contents, &volume.fixed_contents, def.tanks.is_empty()) {
            return Err(place.problem(fixed.span(), "`fixed_contents = true` with no [[tank]]: there are no contents to fix"));
        }
        def.tank_volume = Some(TankVolumeDef {
            volume: total,
            max_rate: place.positive(&volume.max_rate_l_per_s, "max_rate_l_per_s")?,
            holds: volume.holds.as_ref().map(|_| holds),
            fixed_contents,
        });
    }
    if let Some(battery) = &doc.battery {
        def.battery = Some(place.positive(&battery.capacity_j, "capacity_j")?);
        if let Some(rate) = &battery.max_rate_w {
            def.battery_max_rate = Some(place.positive(rate, "max_rate_w")?);
        }
    }
    if let Some(load) = &doc.load {
        def.load_watts = place.finite_at_least(&load.power_w, 0.0, "power_w")?;
        if let Some(test) = &load.test_power_w {
            def.test_load_watts = place.finite_at_least(test, 0.0, "test_power_w")?;
        }
    }
    if let Some(generator) = &doc.generator {
        def.generator_watts = place.finite_at_least(&generator.get_ref().power_w, 0.0, "power_w")?;
    }
    if let Some(solar) = &doc.solar {
        let watts = place.finite_at_least(&solar.power_w, 0.0, "power_w")?;
        let deploy = match (&solar.deploy_animation, &solar.retractable) {
            (Some(animation), retractable) => Some(crate::catalog::DeployDef {
                animation: animation.clone(),
                // The old module's `retractable` defaulted to true.
                retractable: retractable.as_ref().is_none_or(|r| *r.get_ref()),
                seconds: None,
            }),
            (None, Some(retractable)) => {
                return Err(place.problem(retractable.span(), "`retractable` is for a panel with a `deploy_animation`"));
            }
            (None, None) => None,
        };
        def.solar = Some(crate::catalog::SolarDef {
            watts,
            tracking: solar.tracking.unwrap_or(false),
            sun_transform: solar.sun_transform.clone().unwrap_or_default(),
            deploy,
            axis: None,
        });
    }
    // The coolant is the heat bus's (thermal.md THERM-7): its tanks feed
    // nothing by stage, so what burnt it would get none.
    let burnt = |name: &Spanned<String>| -> Result<&ResourceDef, String> {
        let resource = known(name)?;
        if resource.coolant.is_some() {
            return Err(place.problem(name.span(), format!("{:?} is the coolant: nothing can burn it", resource.name)));
        }
        Ok(resource)
    };
    let propellants = |list: &[PropellantDoc], span: Range<usize>, what: &str| -> Result<Vec<Propellant>, String> {
        let mut propellants = Vec::new();
        for p in list {
            let resource = burnt(&p.resource)?;
            propellants.push(Propellant {
                resource: resource.name.clone(),
                ratio: place.positive(&p.ratio, "ratio")?,
                density: resource.density,
            });
        }
        // An engine must burn something that has mass, or its volume flow
        // is undefined.
        if !propellants.iter().any(|p| p.density > 0.0) {
            return Err(place.problem(span, format!("the {what} has no propellant with mass")));
        }
        Ok(propellants)
    };
    if let Some(engine) = &doc.engine {
        let span = engine.span();
        let engine = engine.get_ref();
        let propellants = propellants(&engine.propellant, span, "engine")?;
        let thrust_transform = engine.thrust_transform.clone().unwrap_or_else(|| "thrustTransform".to_string());
        let gimbal = match &engine.gimbal {
            Some(gimbal) => Some(GimbalDef {
                range_deg: place.finite_at_least(&gimbal.range_deg, 0.0, "range_deg")?,
                transform: gimbal.transform.clone().unwrap_or_else(|| thrust_transform.clone()),
            }),
            None => None,
        };
        def.engine = Some(EngineDef {
            max_thrust: place.positive(&engine.thrust_n, "thrust_n")?,
            isp: place.positive(&engine.isp_s, "isp_s")?,
            propellants,
            solid: engine.chemistry.as_deref() == Some(crate::catalog::SOLID_CHEMISTRY),
            chemistry: engine.chemistry.clone().unwrap_or_default(),
            thrust_transform,
            gimbal,
        });
    }
    if let Some(cell) = &doc.fuel_cell {
        let span = cell.span();
        let cell = cell.get_ref();
        let mut reactants = Vec::new();
        for r in &cell.reactant {
            reactants.push((burnt(&r.resource)?.name.clone(), place.positive(&r.rate_l_per_s, "rate_l_per_s")?));
        }
        let start_below = place.finite_at_least(&cell.start_below, 0.0, "start_below")?;
        let stop_above = place.finite_at_least(&cell.stop_above, 0.0, "stop_above")?;
        if !(start_below < stop_above && stop_above <= 1.0) {
            return Err(place.problem(span, "the fuel cell must start below where it stops, within 0..1"));
        }
        let manifold = match (&cell.manifold_l, &cell.manifold_refill_l_per_s) {
            (Some(capacity), Some(refill)) => Some(crate::catalog::ManifoldDef {
                capacity: place.positive(capacity, "manifold_l")?,
                refill_rate: place.positive(refill, "manifold_refill_l_per_s")?,
            }),
            (None, None) => None,
            _ => return Err(place.problem(span, "a fuel cell's manifold needs both `manifold_l` and `manifold_refill_l_per_s`")),
        };
        def.fuel_cell = Some(FuelCellDef {
            watts: place.positive(&cell.power_w, "power_w")?,
            waste_heat_w: place.finite_at_least(&cell.waste_heat_w, 0.0, "waste_heat_w")?,
            reactants,
            start_below,
            stop_above,
            manifold,
        });
    }
    if let Some(decoupler) = &doc.decoupler {
        for feed in &decoupler.crossfeed {
            known(&feed.resource)?;
        }
        def.decoupler = Some(DecouplerDef {
            ejection_impulse: match &decoupler.ejection_impulse_ns {
                Some(impulse) => place.finite_at_least(impulse, 0.0, "ejection_impulse_ns")?,
                None => 0.0,
            },
            explosive_node: match decoupler.explosive_node {
                None | Some(ExplosiveNode::Top) => crate::catalog::ExplosiveNode::Stack("top"),
                Some(ExplosiveNode::Bottom) => crate::catalog::ExplosiveNode::Stack("bottom"),
                Some(ExplosiveNode::Srf) => crate::catalog::ExplosiveNode::Surface,
            },
        });
    }

    if let Some(shape) = &doc.shape {
        def.shape = Some(shape_def(place, shape)?);
    }
    if let Some(wing) = &doc.wing {
        def.wing = Some(wing_def(place, wing)?);
    }
    if let Some(chute) = &doc.parachute {
        def.parachute = Some(parachute_def(place, chute)?);
    }
    if let Some(aero) = &doc.aero {
        place.positive(&aero.max_force_n, "max_force_n")?;
    }

    // Declared, not simulated: checked, and kept as written.
    let declared = |name: &str, span: Range<usize>| -> Result<toml::Value, String> {
        let value = raw[name].clone();
        match bad_number(name, &value) {
            Some(why) => Err(place.problem(span, why)),
            None => Ok(value),
        }
    };
    if let Some(rtg) = &doc.rtg {
        let table = declared("rtg", rtg.span())?;
        if let Some(generator) = &doc.generator {
            return Err(place.problem(generator.span(), "a part has a [generator] or an [rtg], not both"));
        }
        // A generator whose output decays (POW-13), and its heat (POW-67,
        // thermal.md THERM-4).
        def.generator_watts = rtg.get_ref().power_w;
        let r = rtg.get_ref();
        let heat = crate::catalog::RtgHeatDef {
            thermal_w: r.thermal_output_w,
            max_temp_c: r.max_operating_temp_c,
            thermal_mass_j_per_k: r.thermal_mass_j_per_k,
            max_heat_out_w: r.max_heat_out_w,
            vacuum_rejection_w: r.vacuum_rejection_w,
            atm_rejection_w: r.atm_rejection_w,
        };
        if !(heat.thermal_mass_j_per_k > 0.0) || !(heat.max_temp_c > 0.0) {
            return Err(place.problem(rtg.span(), "an RTG's `thermal_mass_j_per_k` and `max_operating_temp_c` are numbers above zero"));
        }
        def.rtg_heat = Some(heat);
        let half_life = rtg.get_ref().half_life_days;
        if !(half_life > 0.0) {
            return Err(place.problem(rtg.span(), format!("`rtg.half_life_days = {half_life}` is not a number above zero")));
        }
        def.rtg_half_life = Some(half_life * SECONDS_PER_DAY);
        let _ = table;
    }
    if let Some(probe) = &doc.probe {
        let _ = declared("probe", probe.span())?;
        let p = probe.get_ref();
        if !(p.command_capacity_bytes > 0.0) {
            return Err(place.problem(probe.span(), "`probe.command_capacity_bytes` is a number above zero"));
        }
        // A store is a probe core's (command.md CMD-1, CMD-5): on any other
        // part it would give authority to a vessel nobody can control.
        if !crate::world::is_core(&def) {
            return Err(place.problem(probe.span(), "a [probe] store is for a probe core: a part with `command = true` and no seats"));
        }
        def.probe = Some(crate::catalog::ProbeDef {
            capacity_bytes: p.command_capacity_bytes,
            decay_bytes_per_s: p.command_decay_bytes_per_s,
            receive_bytes_per_s: p.command_receive_bytes_per_s,
            input_cost_bytes: p.input_cost_bytes_per_s,
        });
    }
    // Science (science.md): where files are kept, and the thermometer.
    if let Some(storage) = &doc.data_storage {
        let _ = declared("data_storage", storage.span())?;
        let bytes = storage.get_ref().capacity_bytes;
        if bytes <= 0 {
            return Err(place.problem(storage.span(), "`data_storage.capacity_bytes` is a number above zero"));
        }
        def.data_storage_bytes = Some(bytes as f64);
    }
    if let Some(t) = &doc.thermometer {
        let _ = declared("thermometer", t.span())?;
        def.thermometer_watts = Some(t.get_ref().power_w);
    }
    if let Some(radiator) = &doc.radiator {
        let _ = declared("radiator", radiator.span())?;
        let r = radiator.get_ref();
        let faces = match (&r.faces, &r.deploy_animation) {
            (None, Some(_)) => Faces::EdgeOn,
            (Some(faces), Some(_)) => {
                return Err(place.problem(faces.span(), "`radiator.faces` is for a fixed radiator: one with a `deploy_animation` turns edge-on to the sun"));
            }
            (None, None) => return Err(place.problem(radiator.span(), "a fixed [radiator] says how many `faces` it has: 1 or 2")),
            (Some(faces), None) => match faces.get_ref() {
                1 => Faces::One,
                2 => Faces::Two,
                _ => return Err(place.problem(faces.span(), "`radiator.faces` is 1 or 2")),
            },
        };
        def.radiator = Some(crate::catalog::RadiatorDef {
            vacuum_w: r.vacuum_cooling_w,
            atm_w: r.atm_cooling_w,
            pump_w_per_w: r.power_per_cooling_w,
            deploy: r.deploy_animation.as_ref().map(|animation| crate::catalog::DeployDef {
                animation: animation.clone(),
                // The old module: a folding radiator folds again in flight.
                retractable: true,
                seconds: None,
            }),
            faces,
            normal: None,
        });
    }
    if let Some(evaporator) = &doc.evaporator {
        let _ = declared("evaporator", evaporator.span())?;
        def.evaporator = Some(crate::catalog::EvaporatorDef { cooling_w: place.positive(&evaporator.get_ref().cooling_w, "cooling_w")? });
    }
    if let Some(rcs) = &doc.rcs {
        let _ = declared("rcs", rcs.span())?;
        let r = rcs.get_ref();
        def.rcs = Some(RcsDef {
            thrust_n: place.positive(&r.thrust_n, "thrust_n")?,
            isp_s: place.positive(&r.isp_s, "isp_s")?,
            propellants: propellants(&r.propellant, rcs.span(), "RCS")?,
            thruster_transform: r.thruster_transform.clone().unwrap_or_else(|| "RCSthruster".to_string()),
        });
    }
    if let Some(wheel) = &doc.reaction_wheel {
        let _ = declared("reaction_wheel", wheel.span())?;
        let w = wheel.get_ref();
        def.wheel = Some(WheelDef { torque_nm: [w.pitch_torque_nm, w.yaw_torque_nm, w.roll_torque_nm], power_w: w.power_w });
    }
    if let Some(engine) = &doc.ion_engine {
        propellants(&engine.get_ref().propellant, engine.span(), "ion engine")?;
    }
    if let Some(light) = &doc.light {
        let watts = light.get_ref().power_w;
        if !(watts.is_finite() && watts >= 0.0) {
            return Err(place.problem(light.span(), format!("`light.power_w = {watts}` is not a number of at least 0")));
        }
        def.light_watts = watts;
    }
    if let Some(antenna) = &doc.antenna {
        let antenna = antenna.get_ref();
        let deploy = match (&antenna.deploy_animation, &antenna.retractable) {
            (Some(animation), retractable) => Some(crate::catalog::DeployDef {
                animation: animation.clone(),
                retractable: retractable.as_ref().is_none_or(|r| *r.get_ref()),
                seconds: None,
            }),
            (None, Some(retractable)) => {
                return Err(place.problem(retractable.span(), "`retractable` is for an antenna with a `deploy_animation`"));
            }
            (None, None) => None,
        };
        def.antenna = Some(crate::catalog::AntennaDef {
            tx_power_w: place.positive(&antenna.tx_power_w, "tx_power_w")?,
            gain: place.positive(&antenna.gain, "gain")?,
            max_rate_bps: place.positive(&antenna.max_rate_bps, "max_rate_bps")?,
            ref_distance_m: place.positive(&antenna.ref_distance_m, "ref_distance_m")?,
            deploy,
        });
    }
    if let Some(leg) = &doc.landing_leg {
        let _ = declared("landing_leg", leg.span())?;
        let l = leg.get_ref();
        let strength_n = place.positive(&l.strength_n, "strength_n")?;
        let preload_n = place.finite_at_least(&l.preload_n, 0.0, "preload_n")?;
        if preload_n >= strength_n {
            return Err(place.problem(l.preload_n.span(), format!("`preload_n = {preload_n}` is not below `strength_n = {strength_n}`")));
        }
        def.leg = Some(crate::catalog::LandingLegDef {
            deploy: crate::catalog::DeployDef { animation: l.deploy_animation.clone(), retractable: true, seconds: Some(place.positive(&l.deploy_s, "deploy_s")?) },
            motor_power_w: place.finite_at_least(&l.motor_power_w, 0.0, "motor_power_w")?,
            deploy_s: *l.deploy_s.get_ref(),
            lift_n: place.positive(&l.lift_n, "lift_n")?,
            travel_m: place.positive(&l.travel_m, "travel_m")?,
            preload_n,
            spring_n_per_m: place.positive(&l.spring_n_per_m, "spring_n_per_m")?,
            damping_in_n_s_per_m: place.positive(&l.damping_in_n_s_per_m, "damping_in_n_s_per_m")?,
            damping_out_n_s_per_m: place.positive(&l.damping_out_n_s_per_m, "damping_out_n_s_per_m")?,
            strength_n,
            stop_m: place.positive(&l.stop_m, "stop_m")?,
            geometry: None,
        });
    }
    let spans: [(&str, Option<Range<usize>>); 4] = [
        ("ion_engine", doc.ion_engine.as_ref().map(Spanned::span)),
        ("docking_port", doc.docking_port.as_ref().map(Spanned::span)),
        ("mystery_goo", doc.mystery_goo.as_ref().map(Spanned::span)),
        ("effects", doc.effects.as_ref().map(Spanned::span)),
    ];
    debug_assert!(spans.iter().map(|(name, _)| *name).eq(INERT_COMPONENTS.iter().copied()));
    for (name, span) in spans {
        if let Some(span) = span {
            def.inert.insert(name.to_string(), declared(name, span)?);
        }
    }
    for path in UNUSED_ATTRIBUTES {
        // Of an inert component nothing is used: it is kept whole.
        if def.inert.contains_key(path.split('.').next().unwrap_or(path)) {
            continue;
        }
        if let Some(value) = at_path(raw, path) {
            def.unused.insert(path.to_string(), value.clone());
        }
    }
    Ok(def)
}

/// A `[wing]`, checked; what is unused of it is checked too, and kept by
/// the caller as written.
fn wing_def(place: &Place, doc: &WingDoc) -> Result<crate::catalog::WingDef, String> {
    let sweep = place.finite(&doc.sweep_deg, "sweep_deg")?;
    if !(-80.0 < sweep && sweep < 80.0) {
        return Err(place.problem(doc.sweep_deg.span(), format!("`sweep_deg = {sweep}` is not a number between -80 and 80")));
    }
    let def = crate::catalog::WingDef {
        span_m: place.positive(&doc.span_m, "span_m")?,
        root_chord_m: place.positive(&doc.root_chord_m, "root_chord_m")?,
        // A pointed tip (a delta, a fin's point) is a planform.
        tip_chord_m: place.finite_at_least(&doc.tip_chord_m, 0.0, "tip_chord_m")?,
        sweep_deg: sweep,
        incidence_deg: doc.incidence_deg.as_ref().map_or(Ok(0.0), |i| place.finite(i, "incidence_deg"))?,
        root_offset_m: match &doc.root_offset_m {
            Some(offset) => {
                let point = *offset.get_ref();
                if !point.iter().all(|x| x.is_finite()) {
                    return Err(place.problem(offset.span(), format!("`root_offset_m = {point:?}` is not a point")));
                }
                point
            }
            None => [0.0; 3],
        },
    };
    place.positive(&doc.thickness_ratio, "thickness_ratio")?;
    if let Some(load) = &doc.max_load_pa {
        place.positive(load, "max_load_pa")?;
    }
    if let Some(control) = &doc.control {
        place.fraction(&control.chord_fraction, "chord_fraction")?;
        place.positive(&control.range_deg, "range_deg")?;
        for flap in &control.flap_positions_deg {
            place.finite(flap, "flap_positions_deg")?;
        }
    }
    Ok(def)
}

/// A `[parachute]`, checked.
fn parachute_def(place: &Place, doc: &ParachuteDoc) -> Result<crate::catalog::ParachuteDef, String> {
    let name = |value: &Option<Spanned<String>>, key: &str| value.as_ref().map_or(Ok(String::new()), |v| place.name(v, key));
    Ok(crate::catalog::ParachuteDef {
        min_pressure_atm: place.positive(&doc.min_pressure_atm, "min_pressure_atm")?,
        deploy_altitude_m: place.positive(&doc.deploy_altitude_m, "deploy_altitude_m")?,
        canopy_area_m2: place.positive(&doc.canopy_area_m2, "canopy_area_m2")?,
        drag_coefficient: place.positive(&doc.drag_coefficient, "drag_coefficient")?,
        semi_deployed_fraction: place.fraction(&doc.semi_deployed_fraction, "semi_deployed_fraction")?,
        deploy_s: place.positive(&doc.deploy_s, "deploy_s")?,
        max_deploy_q_pa: doc.max_deploy_q_pa.as_ref().map(|q| place.positive(q, "max_deploy_q_pa")).transpose()?,
        semi_animation: name(&doc.semi_animation, "semi_animation")?,
        full_animation: name(&doc.full_animation, "full_animation")?,
        canopy_transform: name(&doc.canopy_transform, "canopy_transform")?,
    })
}

/// The most seats a part may have.
const MAX_SEATS: usize = 1000;

/// A `[[seat]]`, checked: a known console, and a rate on a remote console's
/// seat and on no other.
fn seat_def(place: &Place, doc: &Spanned<SeatDoc>) -> Result<SeatDef, String> {
    let seat = doc.get_ref();
    let console = match &seat.console {
        None => None,
        Some(name) => Some(match name.get_ref().as_str() {
            "flight" => Console::Flight,
            "engineering" => Console::Engineering,
            "remote" => Console::Remote,
            other => return Err(place.problem(name.span(), format!("`console = {other:?}` is not flight, engineering or remote"))),
        }),
    };
    let rate = match (console, &seat.remote_command_bytes_per_s) {
        (Some(Console::Remote), Some(rate)) => place.positive(rate, "remote_command_bytes_per_s")?,
        (Some(Console::Remote), None) => {
            return Err(place.problem(doc.span(), "a seat with a remote console gives its `remote_command_bytes_per_s`"));
        }
        (_, Some(rate)) => {
            return Err(place.problem(rate.span(), "`remote_command_bytes_per_s` is for a seat with a remote console"));
        }
        (_, None) => 0.0,
    };
    Ok(SeatDef { console, remote_command_bytes_per_s: rate })
}

/// A `[shape]`, checked: the kind's dimensions and no other, each a sound
/// range.
fn shape_def(place: &Place, doc: &Spanned<ShapeDoc>) -> Result<ShapeDef, String> {
    use crate::shape::{self, DimRange, ShapeKind};
    let span = doc.span();
    let doc = doc.get_ref();
    let kind = match doc.kind {
        ShapeKindDoc::Payload => ShapeKind::Payload,
        ShapeKindDoc::Adapter => ShapeKind::Adapter,
    };
    let given: [(&str, &Option<Spanned<DimDoc>>); 7] = [
        (shape::DIAMETER, &doc.diameter_m),
        (shape::LENGTH, &doc.length_m),
        (shape::TOP_TAPER, &doc.top_taper_fraction),
        (shape::TOP_END, &doc.top_taper_end_fraction),
        (shape::BOTTOM_TAPER, &doc.bottom_taper_fraction),
        (shape::BOTTOM_END, &doc.bottom_taper_end_fraction),
        (shape::MASS, &doc.mass_kg),
    ];
    let kind_name = kind.name();
    // The most a fraction may be: a taper is at most half the length, its
    // end at most the whole diameter.
    let ceiling = |key: &str| match key {
        shape::TOP_TAPER | shape::BOTTOM_TAPER => Some(0.5),
        shape::TOP_END | shape::BOTTOM_END => Some(1.0),
        _ => None,
    };
    let mut dims = BTreeMap::new();
    for (key, dim) in given {
        let wanted = kind.keys().contains(&key);
        let Some(dim) = dim else {
            if wanted {
                return Err(place.problem(span, format!("a {kind_name} shape needs `{key}`")));
            }
            continue;
        };
        if !wanted {
            return Err(place.problem(dim.span(), format!("a {kind_name} shape has no `{key}`")));
        }
        let d = dim.get_ref();
        if ![d.min, d.max, d.default].iter().all(|x| x.is_finite() && *x >= 0.0) {
            return Err(place.problem(dim.span(), format!("`{key}`'s min, max and default are to be numbers of at least 0")));
        }
        if !(d.min <= d.max) {
            return Err(place.problem(dim.span(), format!("`{key}`'s min {} is above its max {}", d.min, d.max)));
        }
        if !(d.min <= d.default && d.default <= d.max) {
            return Err(place.problem(dim.span(), format!("`{key}`'s default {} is not within {} to {}", d.default, d.min, d.max)));
        }
        if let Some(most) = ceiling(key).filter(|most| d.max > *most) {
            return Err(place.problem(dim.span(), format!("`{key}`'s max {} is above {most}", d.max)));
        }
        if matches!(key, shape::DIAMETER | shape::LENGTH) && !(d.min > 0.0) {
            return Err(place.problem(dim.span(), format!("`{key}`'s min is to be above zero")));
        }
        dims.insert(key.to_string(), DimRange { min: d.min, max: d.max, default: d.default });
    }
    Ok(ShapeDef { kind, dims })
}

fn node(place: &Place, doc: &Spanned<NodeDoc>, surface: bool) -> Result<AttachNode, String> {
    let span = doc.span();
    let doc = doc.get_ref();
    if doc.position.iter().chain(&doc.orientation).any(|x| !x.is_finite()) {
        return Err(place.problem(span, "an attach node has a coordinate that is not a number"));
    }
    if surface {
        if doc.id.is_some() || doc.kind.is_some() {
            return Err(place.problem(span, "a surface node has no `id` or `kind`"));
        }
        return Ok(attach_node(SURFACE_NODE_ID, NodeKind::Surface, doc.position, doc.orientation, doc.size));
    }
    let id = doc.id.as_deref().ok_or_else(|| place.problem(span.clone(), "an attach node has no `id`"))?;
    let kind = match doc.kind.ok_or_else(|| place.problem(span, "an attach node has no `kind`"))? {
        KindDoc::Stack => NodeKind::Stack,
        KindDoc::Dock => NodeKind::Dock,
    };
    Ok(attach_node(id, kind, doc.position, doc.orientation, doc.size))
}

fn node_set(place: &Place, doc: &NodesDoc) -> Result<(String, NodeSet), String> {
    let name = place.name(&doc.part, "part")?;
    let list = |nodes: &[Spanned<NodeDoc>]| nodes.iter().map(|n| node(place, n, false)).collect::<Result<Vec<_>, _>>();
    let mut set = NodeSet {
        nodes: list(&doc.nodes)?,
        surface: doc.surface.as_ref().map(|n| node(place, n, true)).transpose()?,
        variants: BTreeMap::new(),
        bounds: None,
    };
    for v in &doc.variant {
        let variant = place.name(&v.name, "name")?;
        let nodes = list(&v.nodes)?;
        // A variant moves nodes; it does not add, remove or reorder them.
        if nodes.len() != set.nodes.len() || nodes.iter().zip(&set.nodes).any(|(a, b)| a.id != b.id) {
            return Err(place.problem(v.name.span(), format!("variant {variant:?} of part {name:?} does not have the part's own nodes, in order")));
        }
        if set.variants.insert(variant.clone(), nodes).is_some() {
            return Err(place.problem(v.name.span(), format!("variant {variant:?} of part {name:?} is given twice")));
        }
    }
    Ok((name, set))
}

/// A body file, checked (the module documentation, "Bodies"): the numbers
/// as written make an atmosphere, which `nova_sim::check_atmosphere` holds
/// to the rules (the one place they are checked, for files and peers
/// alike); the first rule broken is a problem at the number that breaks it.
fn body(place: &Place, doc: &BodyDoc) -> Result<BodyDef, String> {
    use nova_sim::{AtmosphereCurve, AtmosphereFault, KeyField, KeyRule};
    let name = place.name(&doc.body, "body")?;
    let span = doc.body.span();
    let Some(air) = &doc.atmosphere else {
        return Err(place.problem(span, format!("body {name:?} has no [atmosphere]")));
    };
    let pressure: Vec<CurveKeyDoc> =
        air.pressure.get_ref().iter().map(|k| [&k.altitude_m, &k.pa, &k.in_pa_per_m, &k.out_pa_per_m]).collect();
    let temperature: Vec<CurveKeyDoc> =
        air.temperature.get_ref().iter().map(|k| [&k.altitude_m, &k.k, &k.in_k_per_m, &k.out_k_per_m]).collect();
    let curve = |keys: &[CurveKeyDoc]| {
        nova_sim::FloatCurve::new(
            keys.iter()
                .map(|[t, v, i, o]| nova_sim::FloatCurveKey {
                    time: *t.get_ref(),
                    value: *v.get_ref(),
                    in_tangent: *i.get_ref(),
                    out_tangent: *o.get_ref(),
                })
                .collect(),
        )
    };
    let atmosphere = nova_sim::Atmosphere {
        depth_m: *air.depth_m.get_ref(),
        pressure_curve_pa: curve(&pressure),
        temperature_curve_k: curve(&temperature),
        molar_mass_kg_per_mol: *air.molar_mass_kg_per_mol.get_ref(),
        adiabatic_index: *air.adiabatic_index.get_ref(),
    };
    let Err(fault) = nova_sim::check_atmosphere(&atmosphere) else {
        return Ok(BodyDef { name, atmosphere, file: place.file.path.clone() });
    };
    // Each curve as written: its name, its keys, the names of a key's
    // numbers, and the bound on its values.
    let written = |c: AtmosphereCurve| match c {
        AtmosphereCurve::Pressure => ("pressure", air.pressure.span(), &pressure, ["altitude_m", "pa", "in_pa_per_m", "out_pa_per_m"], "at least"),
        AtmosphereCurve::Temperature => ("temperature", air.temperature.span(), &temperature, ["altitude_m", "k", "in_k_per_m", "out_k_per_m"], "above"),
    };
    let scalar = |value: &Spanned<f64>, key: &str, bound: &str| {
        place.problem(value.span(), format!("`{key} = {}` is not a number above {bound}", value.get_ref()))
    };
    Err(match fault {
        AtmosphereFault::Depth => scalar(&air.depth_m, "depth_m", "zero"),
        AtmosphereFault::MolarMass => scalar(&air.molar_mass_kg_per_mol, "molar_mass_kg_per_mol", "zero"),
        AtmosphereFault::AdiabaticIndex => scalar(&air.adiabatic_index, "adiabatic_index", "1"),
        AtmosphereFault::TooFewKeys { curve } => {
            let (name, span, keys, _, _) = written(curve);
            place.problem(span, format!("the {name} curve has {} keys, not at least two", keys.len()))
        }
        AtmosphereFault::Key { curve, key, rule } => {
            let (name, _, keys, names, bound) = written(curve);
            let at = |field: usize| (keys[key][field].span(), *keys[key][field].get_ref());
            let (altitude_span, time) = at(0);
            match rule {
                KeyRule::NotFinite(field) => {
                    let field = match field {
                        KeyField::Altitude => 0,
                        KeyField::Value => 1,
                        KeyField::InTangent => 2,
                        KeyField::OutTangent => 3,
                    };
                    let (span, x) = at(field);
                    place.problem(span, format!("`{} = {x}` is not a finite number", names[field]))
                }
                KeyRule::ValueTooLow => {
                    let (span, x) = at(1);
                    place.problem(span, format!("`{} = {x}` is not a number {bound} 0", names[1]))
                }
                KeyRule::FirstNotAtZero => place.problem(altitude_span, format!("the {name} curve starts at `altitude_m = {time}`, not 0")),
                KeyRule::NotIncreasing => {
                    let previous = *keys[key - 1][0].get_ref();
                    place.problem(altitude_span, format!("`altitude_m = {time}` is not above the key before it ({previous})"))
                }
                KeyRule::AboveTop => place.problem(
                    altitude_span,
                    format!("`altitude_m = {time}` is above the top of the atmosphere ({})", air.depth_m.get_ref()),
                ),
            }
        }
    })
}

/// Whether a file is a body's: `body` at the top.
fn is_body(text: &str) -> bool {
    toml::from_str::<toml::Table>(text).is_ok_and(|t| t.contains_key("body"))
}

/// Which of the two shapes a file has: one with `[[resource]]`,
/// `[[attach_nodes]]`, `[[category]]` or `[kerbal]` at the top is data,
/// anything else is a part.
fn is_data(text: &str) -> bool {
    toml::from_str::<toml::Table>(text)
        .is_ok_and(|t| t.contains_key("resource") || t.contains_key("attach_nodes") || t.contains_key("category") || t.contains_key("kerbal"))
}

/// What a path of group keys leads to.
#[derive(Clone, Copy, PartialEq)]
enum GroupKind {
    Category,
    /// A section with subsections.
    Divided,
    /// A section with no subsections, or a subsection: where parts go.
    Leaf,
}

/// The tree a groups file declares, and every path in it.
fn groups(place: &Place, doc: &GroupsDoc) -> Result<(Vec<GroupNode>, BTreeMap<String, GroupKind>), String> {
    let key = |key: &Spanned<String>| -> Result<String, String> {
        let k = key.get_ref();
        if k.is_empty() || !k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return Err(place.problem(key.span(), format!("`key = {k:?}` is not a key: lower-case letters, digits and `-`")));
        }
        Ok(k.clone())
    };
    let mut paths = BTreeMap::new();
    // A node of `parent` (a path; empty for a category), checked and noted.
    let mut node = |parent: &str, what: &str, k: &Spanned<String>, title: &Spanned<String>, kind: GroupKind| -> Result<GroupNode, String> {
        let own = key(k)?;
        let path = if parent.is_empty() { own.clone() } else { format!("{parent}.{own}") };
        if paths.insert(path, kind).is_some() {
            let of = if parent.is_empty() { String::new() } else { format!(" of {parent:?}") };
            return Err(place.problem(k.span(), format!("{own:?} is already a {what}{of}")));
        }
        Ok(GroupNode { key: own, title: place.name(title, "title")?, children: Vec::new() })
    };
    let mut tree = Vec::new();
    for c in &doc.category {
        let mut category = node("", "category", &c.key, &c.title, GroupKind::Category)?;
        for s in &c.section {
            let kind = if s.subsection.is_empty() { GroupKind::Leaf } else { GroupKind::Divided };
            let mut section = node(&category.key, "section", &s.key, &s.title, kind)?;
            let path = format!("{}.{}", category.key, section.key);
            for sub in &s.subsection {
                section.children.push(node(&path, "subsection", &sub.key, &sub.title, GroupKind::Leaf)?);
            }
            category.children.push(section);
        }
        tree.push(category);
    }
    Ok((tree, paths))
}

/// A part's `group`, if it names a place for a part. With no tree to check
/// it against (`groups` is None: the file of groups is missing or wrong,
/// and that is a problem of its own), it is taken as written.
fn group_of(place: &Place, group: &Spanned<String>, groups: Option<&BTreeMap<String, GroupKind>>) -> Result<String, String> {
    let path = group.get_ref();
    let Some(groups) = groups else { return Ok(path.clone()) };
    match groups.get(path) {
        Some(GroupKind::Leaf) => Ok(path.clone()),
        Some(GroupKind::Category) => Err(place.problem(group.span(), format!("group {path:?} is a category, which has sections: name one of them"))),
        Some(GroupKind::Divided) => Err(place.problem(group.span(), format!("group {path:?} has subsections: name one of them"))),
        None => Err(place.problem(group.span(), format!("group {path:?} is not declared by any [[category]]"))),
    }
}

/// Read every definition in `files`. See the module documentation.
pub fn read(files: &[SourceFile]) -> Definitions {
    let mut out = Definitions::default();
    let mut resources: BTreeMap<String, ResourceDef> = BTreeMap::new();
    let mut resource_files: BTreeMap<String, String> = BTreeMap::new();
    // The resource that is coolant, and the file that says so.
    let mut coolant_of: Option<(String, String)> = None;
    let mut node_files: BTreeMap<String, String> = BTreeMap::new();
    let mut part_files: Vec<&SourceFile> = Vec::new();
    // The declared tree's paths; None until a file of groups is read
    // without a problem.
    let mut group_paths: Option<BTreeMap<String, GroupKind>> = None;
    let mut groups_file: Option<&str> = None;
    // A file of groups, or a file that might have been one (not TOML at
    // all), has a problem already: parts are not checked against a tree
    // that is not there, and its absence is not said again.
    let mut groups_unread = false;
    let mut crew_file: Option<&str> = None;

    let mut body_files: BTreeMap<String, String> = BTreeMap::new();

    // Resources, groups and extracted nodes first: parts name them.
    for file in files {
        let place = Place { file };
        if is_body(&file.text) {
            let doc: BodyDoc = match toml::from_str(&file.text) {
                Ok(doc) => doc,
                Err(e) => {
                    out.problems.push(place.toml(&e));
                    continue;
                }
            };
            match body(&place, &doc) {
                Ok(def) => match body_files.get(&def.name) {
                    Some(first) => out.problems.push(place.problem(doc.body.span(), format!("body {:?} is already defined in {first}", def.name))),
                    None => {
                        body_files.insert(def.name.clone(), file.path.clone());
                        out.bodies.push(def);
                    }
                },
                Err(why) => out.problems.push(why),
            }
            continue;
        }
        if !is_data(&file.text) {
            part_files.push(file);
            continue;
        }
        if toml::from_str::<toml::Table>(&file.text).is_ok_and(|t| t.contains_key("category")) {
            let doc: GroupsDoc = match toml::from_str(&file.text) {
                Ok(doc) => doc,
                Err(e) => {
                    out.problems.push(place.toml(&e));
                    groups_unread = true;
                    continue;
                }
            };
            if let Some(first) = groups_file {
                let at = doc.category.first().map_or(0, |c| c.key.span().start);
                out.problems.push(place.problem(at..at, format!("the groups are already declared in {first}")));
                continue;
            }
            groups_file = Some(&file.path);
            match groups(&place, &doc) {
                Ok((tree, paths)) => {
                    out.groups = tree;
                    group_paths = Some(paths);
                }
                Err(why) => {
                    out.problems.push(why);
                    groups_unread = true;
                }
            }
            continue;
        }
        if toml::from_str::<toml::Table>(&file.text).is_ok_and(|t| t.contains_key("kerbal")) {
            let doc: CrewDoc = match toml::from_str(&file.text) {
                Ok(doc) => doc,
                Err(e) => {
                    out.problems.push(place.toml(&e));
                    continue;
                }
            };
            if let Some(first) = crew_file {
                out.problems.push(place.problem(doc.kerbal.mass_kg.span(), format!("a kerbal's mass is already given in {first}")));
                continue;
            }
            match place.finite_at_least(&doc.kerbal.mass_kg, 0.0, "mass_kg") {
                Ok(kg) => {
                    crew_file = Some(&file.path);
                    out.kerbal_mass_kg = Some(kg);
                }
                Err(why) => out.problems.push(why),
            }
            continue;
        }
        let doc: DataDoc = match toml::from_str(&file.text) {
            Ok(doc) => doc,
            Err(e) => {
                out.problems.push(place.toml(&e));
                continue;
            }
        };
        for r in &doc.resource {
            let read = || -> Result<ResourceDef, String> {
                Ok(ResourceDef {
                    name: place.name(&r.name, "name")?,
                    abbreviation: match &r.abbreviation {
                        Some(short) => place.name(short, "abbreviation")?,
                        None => String::new(),
                    },
                    density: place.finite_at_least(&r.density_kg_per_l, 0.0, "density_kg_per_l")?,
                    boiloff_per_second: match (&r.boiloff_per_s, &r.boiloff_per_day) {
                        (Some(_), Some(day)) => {
                            return Err(place.problem(day.span(), "a resource has `boiloff_per_s` or `boiloff_per_day`, not both"))
                        }
                        (Some(rate), None) => place.finite_at_least(rate, 0.0, "boiloff_per_s")?,
                        (None, Some(day)) => place.finite_at_least(day, 0.0, "boiloff_per_day")? / SECONDS_PER_DAY,
                        (None, None) => 0.0,
                    },
                    boiling_point_k: match &r.boiling_point_k {
                        Some(k) => place.finite_at_least(k, 0.0, "boiling_point_k")?,
                        None => 0.0,
                    },
                    latent_heat_j_per_kg: match &r.latent_heat_j_per_kg {
                        Some(j) => place.finite_at_least(j, 0.0, "latent_heat_j_per_kg")?,
                        None => 0.0,
                    },
                    fluid: match &r.fluid {
                        Some(fluid) if *fluid.get_ref() && !(*r.density_kg_per_l.get_ref() > 0.0) => {
                            return Err(place.problem(fluid.span(), "a resource with no density is not a fluid: no tank holds it"))
                        }
                        Some(fluid) => *fluid.get_ref(),
                        None => *r.density_kg_per_l.get_ref() > 0.0,
                    },
                    coolant: match &r.coolant {
                        Some(c) => Some(coolant(&place, c, *r.density_kg_per_l.get_ref())?),
                        None => None,
                    },
                })
            };
            match read() {
                Ok(def) => match resource_files.get(&def.name) {
                    Some(first) => out.problems.push(place.problem(r.name.span(), format!("resource {:?} is already defined in {first}", def.name))),
                    None => {
                        if let Some(c) = &r.coolant {
                            if let Some((name, first)) = &coolant_of {
                                out.problems.push(place.problem(c.span(), format!("the coolant is already {name:?}, in {first}: only one resource can be")));
                                continue;
                            }
                            coolant_of = Some((def.name.clone(), file.path.clone()));
                        }
                        resource_files.insert(def.name.clone(), file.path.clone());
                        resources.insert(def.name.clone(), def);
                    }
                },
                Err(why) => out.problems.push(why),
            }
        }
        for n in &doc.attach_nodes {
            match node_set(&place, n) {
                Ok((name, set)) => match node_files.get(&name) {
                    Some(first) => out.problems.push(place.problem(n.part.span(), format!("the attach nodes of part {name:?} are already given in {first}"))),
                    None => {
                        node_files.insert(name.clone(), file.path.clone());
                        out.attach_nodes.insert(name, set);
                    }
                },
                Err(why) => out.problems.push(why),
            }
        }
    }

    if group_paths.is_none() && !groups_unread && !part_files.is_empty() {
        let unreadable = part_files.iter().any(|f| toml::from_str::<toml::Table>(&f.text).is_err());
        if !unreadable {
            out.problems.push("no file declares the groups of parts ([[category]], in Parts/groups.toml): no part's `group` can be placed".to_string());
        }
    }
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for file in part_files {
        let place = Place { file };
        let (doc, raw): (PartDoc, toml::Table) = match (toml::from_str(&file.text), toml::from_str(&file.text)) {
            (Ok(doc), Ok(raw)) => (doc, raw),
            (Err(e), _) | (_, Err(e)) => {
                out.problems.push(place.toml(&e));
                continue;
            }
        };
        let span = doc.part.span();
        match part(&place, doc, &raw, &resources, group_paths.as_ref()) {
            Ok(def) => match seen.get(&def.name) {
                // One definition per part: there is no telling which is meant.
                Some(first) => out.problems.push(place.problem(span, format!("part {:?} is already defined in {first}", def.name))),
                None => {
                    seen.insert(def.name.clone(), file.path.clone());
                    out.parts.push(def);
                }
            },
            Err(why) => out.problems.push(why),
        }
    }
    out.resources = resources.into_values().collect();
    out
}

/// Attach nodes as an `[[attach_nodes]]` file: what [`read`] reads back
/// exactly. `header` is written first, as comment lines.
pub fn write_attach_nodes(header: &str, sets: &BTreeMap<String, NodeSet>) -> String {
    fn vector(v: [f64; 3]) -> String {
        // The shortest text that gives the 32-bit number back.
        format!("[{:?}, {:?}, {:?}]", v[0] as f32, v[1] as f32, v[2] as f32)
    }
    fn node(n: &AttachNode) -> String {
        let kind = match n.kind {
            NodeKind::Stack => "stack",
            NodeKind::Dock => "dock",
            NodeKind::Surface => {
                return format!("{{ position = {}, orientation = {}, size = {} }}", vector(n.position), vector(n.orientation), n.size)
            }
        };
        format!(
            "{{ id = {}, kind = \"{kind}\", position = {}, orientation = {}, size = {} }}",
            toml::Value::String(n.id.clone()),
            vector(n.position),
            vector(n.orientation),
            n.size
        )
    }
    fn list(nodes: &[AttachNode]) -> String {
        if nodes.is_empty() {
            return "nodes = []\n".to_string();
        }
        let mut out = "nodes = [\n".to_string();
        for n in nodes {
            out.push_str(&format!("  {},\n", node(n)));
        }
        out.push_str("]\n");
        out
    }
    let mut out = String::new();
    for line in header.lines() {
        out.push_str(&format!("# {line}\n"));
    }
    for (name, set) in sets {
        out.push_str(&format!("\n[[attach_nodes]]\npart = {}\n", toml::Value::String(name.clone())));
        out.push_str(&list(&set.nodes));
        if let Some(surface) = &set.surface {
            out.push_str(&format!("surface = {}\n", node(surface)));
        }
        for (variant, nodes) in &set.variants {
            out.push_str(&format!("\n[[attach_nodes.variant]]\nname = {}\n", toml::Value::String(variant.clone())));
            out.push_str(&list(nodes));
        }
    }
    out
}

/// Every `*.toml` file below `dir`, in path order. `label` stands for `dir`
/// in the paths messages show.
pub fn read_dir(dir: &Path, label: &str) -> std::io::Result<Vec<SourceFile>> {
    fn walk(dir: &Path, found: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            // Following links: a test install is made of them.
            if std::fs::metadata(&path)?.is_dir() {
                walk(&path, found)?;
            } else if path.extension().is_some_and(|e| e == "toml") {
                found.push(path);
            }
        }
        Ok(())
    }
    let mut paths = Vec::new();
    walk(dir, &mut paths)?;
    paths.sort();
    let mut files = Vec::new();
    for path in paths {
        let relative = path.strip_prefix(dir).unwrap_or(&path).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let bytes = std::fs::read(&path)?;
        // A file that is not UTF-8 is reported where the others are: as a
        // problem with that file, by the TOML reader.
        files.push(SourceFile { path: format!("{label}/{relative}"), text: String::from_utf8_lossy(&bytes).into_owned() });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A part's strength, which every part file states (`[structure]`): put
    /// last in a file, after its other tables.
    const STRUCTURE: &str = "\n[structure]\nbreaking_force_kn = 22\nbreaking_torque_knm = 22\ncrash_tolerance_m_s = 9\n";
    const RESOURCES: &str = "[[resource]]\nname = \"Fuel\"\ndensity_kg_per_l = 0.8\n\n[[resource]]\nname = \"Charge\"\ndensity_kg_per_l = 0\n";
    /// One category of one section, `c.s`, for parts to name.
    const GROUPS: &str = "[[category]]\nkey = \"c\"\ntitle = \"C\"\n[[category.section]]\nkey = \"s\"\ntitle = \"S\"\n";

    fn files(texts: &[(&str, &str)]) -> Vec<SourceFile> {
        texts.iter().map(|(path, text)| SourceFile { path: path.to_string(), text: text.to_string() }).collect()
    }

    fn part_with(body: &str) -> Definitions {
        let text = format!("part = \"thing.one\"\ngroup = \"c.s\"\ndry_mass_kg = 500\n{body}\n{STRUCTURE}");
        read(&files(&[("r.toml", RESOURCES), ("g.toml", GROUPS), ("Parts/p.toml", &text)]))
    }

    #[test]
    fn a_part_file_is_the_parts_simulation_data() {
        let d = part_with(
            "command = true\nstand_in = true\n[[tank]]\nresource = \"Fuel\"\ncapacity_l = 100\ninsulation = \"zbo\"\n[battery]\ncapacity_j = 5\n[load]\npower_w = 2\n[engine]\nthrust_n = 1000\nisp_s = 300\n[[engine.propellant]]\nresource = \"Fuel\"\nratio = 1\n[decoupler]\nejection_impulse_ns = 40",
        );
        assert_eq!(d.problems, Vec::<String>::new());
        let p = &d.parts[0];
        assert_eq!((p.name.as_str(), p.file.as_str(), p.group.as_str()), ("thing.one", "Parts/p.toml", "c.s"));
        assert!(p.command && p.stand_in);
        assert_eq!(p.dry_mass, 500.0);
        assert_eq!(p.tanks, vec![TankDef::full("Fuel", 100.0, TIER_ZBO)]);
        assert_eq!((p.battery, p.load_watts), (Some(5.0), 2.0));
        let e = p.engine.as_ref().unwrap();
        assert_eq!((e.max_thrust, e.isp, e.thrust_transform.as_str()), (1000.0, 300.0, "thrustTransform"));
        assert_eq!(e.propellants[0].density, 0.8);
        assert_eq!(p.decoupler, Some(DecouplerDef { ejection_impulse: 40.0, explosive_node: crate::catalog::ExplosiveNode::Stack("top") }));
        assert!(p.attach_nodes.is_empty(), "attach nodes are KSP's to say");
    }

    #[test]
    fn a_part_with_only_a_name_and_a_mass_is_structural() {
        let d = part_with("");
        assert_eq!(d.problems, Vec::<String>::new());
        let p = &d.parts[0];
        assert!(p.engine.is_none() && p.tanks.is_empty() && !p.command && !p.stand_in && p.decoupler.is_none());
        // A decoupler with nothing said about it pushes nothing.
        assert_eq!(part_with("[decoupler]").parts[0].decoupler, Some(DecouplerDef { ejection_impulse: 0.0, explosive_node: crate::catalog::ExplosiveNode::Stack("top") }));
    }

    /// Every kind of wrong part file: what is wrong with it, the body, and
    /// the place and words its problem must have.
    #[test]
    fn a_part_file_is_read_strictly_and_a_wrong_one_is_a_problem_naming_file_line_and_column() {
        let wrong: &[(&str, &str, &str, &str)] = &[
            ("a misspelt key", "comand = true", "Parts/p.toml:4:1", "unknown field `comand`"),
            ("a misspelt table", "[[tanks]]\nresource = \"Fuel\"", "Parts/p.toml:4:3", "unknown field `tanks`"),
            ("an unknown resource", "[[tank]]\nresource = \"Unobtainium\"\ncapacity_l = 1", "Parts/p.toml:5:12", "resource \"Unobtainium\" is not defined"),
            ("a tank with no capacity", "[[tank]]\nresource = \"Fuel\"", "Parts/p.toml:4:1", "missing field `capacity_l`"),
            ("a negative capacity", "[[tank]]\nresource = \"Fuel\"\ncapacity_l = -1", "Parts/p.toml:6:14", "`capacity_l = -1` is not a number of at least 0"),
            ("a capacity that is not a number", "[[tank]]\nresource = \"Fuel\"\ncapacity_l = \"lots\"", "Parts/p.toml:6:14", "invalid type: string \"lots\", expected f64"),
            ("an unknown insulation", "[[tank]]\nresource = \"Fuel\"\ncapacity_l = 1\ninsulation = \"wool\"", "Parts/p.toml:7:14", "unknown variant `wool`"),
            ("an engine with no thrust", "[engine]\nthrust_n = 0\nisp_s = 300\n[[engine.propellant]]\nresource = \"Fuel\"\nratio = 1", "Parts/p.toml:5:12", "`thrust_n = 0` is not a number above zero"),
            ("an engine burning nothing", "[engine]\nthrust_n = 1\nisp_s = 300", "Parts/p.toml:4:1", "the engine has no propellant with mass"),
            ("an engine burning only charge", "[engine]\nthrust_n = 1\nisp_s = 300\n[[engine.propellant]]\nresource = \"Charge\"\nratio = 1", "Parts/p.toml:4:1", "the engine has no propellant with mass"),
            ("two engines", "[engine]\nthrust_n = 1\nisp_s = 1\n[engine]\nthrust_n = 1\nisp_s = 1", "Parts/p.toml:7:2", "duplicate key"),
            ("a key twice", "command = true\ncommand = false", "Parts/p.toml:5:1", "duplicate key"),
            ("a truth that is neither", "command = \"maybe\"", "Parts/p.toml:4:11", "invalid type: string \"maybe\", expected a boolean"),
            ("an empty battery", "[battery]\ncapacity_j = 0", "Parts/p.toml:5:14", "`capacity_j = 0` is not a number above zero"),
            ("a NaN load", "[load]\npower_w = nan", "Parts/p.toml:5:11", "`power_w = NaN` is not a number of at least 0"),
            ("a fuel cell that stops below where it starts", "[fuel_cell]\npower_w = 1\nwaste_heat_w = 1\nstart_below = 0.8\nstop_above = 0.2", "Parts/p.toml:4:1", "must start below where it stops"),
            ("a fuel cell that does not say what heat it gives off", "[fuel_cell]\npower_w = 1\nstart_below = 0.2\nstop_above = 0.8", "Parts/p.toml:4:1", "missing field `waste_heat_w`"),
            ("an unknown key in a component", "[load]\npower_w = 1\nvolts = 2", "Parts/p.toml:6:1", "unknown field `volts`"),
            ("a negative impulse", "[decoupler]\nejection_impulse_ns = -1", "Parts/p.toml:5:23", "`ejection_impulse_ns = -1`"),
            ("text that is not TOML", "this is not toml", "Parts/p.toml:4:6", "expected"),
        ];
        let mut unexpected = Vec::new();
        for (what, body, place, words) in wrong {
            let d = part_with(body);
            assert_eq!(d.problems.len(), 1, "{what}: {:?}", d.problems);
            let problem = &d.problems[0];
            if !problem.starts_with(&format!("{place}: ")) || !problem.contains(words) {
                unexpected.push(format!("{what}: {problem}"));
            }
            assert!(d.parts.is_empty(), "{what}: a wrong definition is not used");
            assert_eq!(d.resources.len(), 2, "{what}: the other files are");
        }
        assert_eq!(unexpected, Vec::<String>::new());
    }

    #[test]
    fn a_tank_volume_is_divided_by_its_tanks_and_holds_what_it_says() {
        let d = part_with("[tank_volume]\nvolume_l = 100\nmax_rate_l_per_s = 10\n[[tank]]\nresource = \"Fuel\"\ncapacity_l = 60\n[[tank]]\nresource = \"Fuel\"\ncapacity_l = 40");
        assert_eq!(d.problems, Vec::<String>::new());
        let p = &d.parts[0];
        assert_eq!(p.tank_volume, Some(TankVolumeDef { volume: 100.0, max_rate: 10.0, holds: None, fixed_contents: false }));
        assert_eq!(p.tanks.iter().map(|t| t.capacity).collect::<Vec<_>>(), vec![60.0, 40.0], "the tanks are the default loadout, as before");
        assert!(p.unused.contains_key("tank_volume") && p.inert.is_empty());
        // A volume with nothing in it by default, and one that holds one thing only.
        let d = part_with("[tank_volume]\nvolume_l = 100\nmax_rate_l_per_s = 10\nholds = [\"Fuel\"]");
        assert_eq!(d.problems, Vec::<String>::new());
        assert_eq!(d.parts[0].tank_volume.as_ref().unwrap().holds, Some(vec!["Fuel".to_string()]));
        assert!(!d.parts[0].tank_volume.as_ref().unwrap().fixed_contents, "what it may hold is not what it does hold");
        assert!(d.parts[0].tanks.is_empty());
        // A tank built for what it lists.
        let d = part_with("[tank_volume]\nvolume_l = 100\nmax_rate_l_per_s = 10\nfixed_contents = true\n[[tank]]\nresource = \"Fuel\"\ncapacity_l = 100");
        assert_eq!(d.problems, Vec::<String>::new());
        assert!(d.parts[0].tank_volume.as_ref().unwrap().fixed_contents);

        let wrong: &[(&str, &str, &str, &str)] = &[
            ("tanks that overflow it", "[tank_volume]\nvolume_l = 100\nmax_rate_l_per_s = 10\n[[tank]]\nresource = \"Fuel\"\ncapacity_l = 101", "Parts/p.toml:4:1", "take 101 L, more than the tank volume's 100 L"),
            // Insulation takes room: 96 L under zbo is 105.6 L of the volume.
            ("insulation that overflows it", "[tank_volume]\nvolume_l = 100\nmax_rate_l_per_s = 10\n[[tank]]\nresource = \"Fuel\"\ncapacity_l = 96\ninsulation = \"zbo\"", "Parts/p.toml:4:1", "more than the tank volume's 100 L"),
            ("a tank of what it does not hold", "[tank_volume]\nvolume_l = 100\nmax_rate_l_per_s = 10\nholds = [\"Charge\"]\n[[tank]]\nresource = \"Fuel\"\ncapacity_l = 1", "Parts/p.toml:9:12", "the tank volume does not hold \"Fuel\""),
            ("holding an unknown resource", "[tank_volume]\nvolume_l = 100\nmax_rate_l_per_s = 10\nholds = [\"Unobtainium\"]", "Parts/p.toml:7:10", "resource \"Unobtainium\" is not defined"),
            ("fixed contents with no contents", "[tank_volume]\nvolume_l = 100\nmax_rate_l_per_s = 10\nfixed_contents = true", "Parts/p.toml:7:18", "`fixed_contents = true` with no [[tank]]"),
            ("no volume", "[tank_volume]\nmax_rate_l_per_s = 10", "Parts/p.toml:4:1", "missing field `volume_l`"),
            ("no rate", "[tank_volume]\nvolume_l = 10", "Parts/p.toml:4:1", "missing field `max_rate_l_per_s`"),
            ("a volume of nothing", "[tank_volume]\nvolume_l = 0\nmax_rate_l_per_s = 10", "Parts/p.toml:5:12", "`volume_l = 0` is not a number above zero"),
        ];
        for (what, body, place, words) in wrong {
            let d = part_with(body);
            assert_eq!(d.problems.len(), 1, "{what}: {:?}", d.problems);
            assert!(d.problems[0].starts_with(&format!("{place}: ")) && d.problems[0].contains(words), "{what}: {}", d.problems[0]);
            assert!(d.parts.is_empty(), "{what}");
        }
        // 95 L under zbo is 104.5 L; 90 L is 99 L and fits.
        assert_eq!(part_with("[tank_volume]\nvolume_l = 100\nmax_rate_l_per_s = 10\n[[tank]]\nresource = \"Fuel\"\ncapacity_l = 90\ninsulation = \"zbo\"").problems, Vec::<String>::new());
        assert_eq!((insulation_volume_penalty(TIER_MLI), insulation_volume_penalty(TIER_HEAVY_MLI), insulation_volume_penalty(TIER_BAC), insulation_volume_penalty(TIER_ZBO)), (0.0, 0.05, 0.05, 0.10));
    }

    /// One of every component the server does not simulate, as a part
    /// might carry them.
    const DECLARED: &str = r#"[[seat]]
console = "flight"
[[seat]]
console = "remote"
remote_command_bytes_per_s = 200
[load]
power_w = 5
test_power_w = 1000
[battery]
capacity_j = 100
max_rate_w = 10
[engine]
thrust_n = 1000
isp_s = 300
class = "vacuum"
chemistry = "fuelox"
[engine.gimbal]
range_deg = 3
transform = "Gimbal"
[[engine.propellant]]
resource = "Fuel"
ratio = 1
[decoupler]
ejection_impulse_ns = 10
explosive_node = "srf"
[[decoupler.crossfeed]]
resource = "Fuel"
direction = "up"
[fuel_cell]
power_w = 50
waste_heat_w = 55
start_below = 0.2
stop_above = 0.8
manifold_l = 1.5
manifold_refill_l_per_s = 0.1
[rtg]
power_w = 125
half_life_days = 32032
thermal_output_w = 2000
max_operating_temp_c = 525
thermal_mass_j_per_k = 2000
max_heat_out_w = 3000
vacuum_rejection_w = 1800
atm_rejection_w = 2200
[solar]
power_w = 60
tracking = true
sun_transform = "suncatcher"
deploy_animation = "solarpanels"
retractable = false
[reaction_wheel]
pitch_torque_nm = 5000
yaw_torque_nm = 5000
roll_torque_nm = 5000
power_w = 250
[rcs]
thrust_n = 1000
isp_s = 230
thruster_transform = "RCSthruster"
[[rcs.propellant]]
resource = "Fuel"
ratio = 1
[ion_engine]
thrust_n = 90
isp_s = 3100
class = "ionic"
rated_power_w = 2300
jet_efficiency = 0.66
thermal_mass_j_per_k = 5000
ambient_k = 290
max_operating_temp_k = 1500
max_heat_rejection_w = 1500
trip_propellant_shortfall = 0.05
[[ion_engine.propellant]]
resource = "Fuel"
ratio = 1
[antenna]
tx_power_w = 5
gain = 1
max_rate_bps = 50
ref_distance_m = 1000
deploy_animation = "antenna"
[docking_port]
node_type = "size1"
node_transform = "dockingNode"
reference_node = "top"
control_transform = "controlNode"
undock_impulse_ns = 150
[data_storage]
capacity_bytes = 102400
[light]
power_w = 50
[thermometer]
power_w = 10
[mystery_goo]
capacity = 3
deploy_animation = "Deploy"
allowed_samples = ["prime", "dark"]
initial_samples = ["prime", "prime", "dark"]
[landing_leg]
deploy_animation = "Deploy"
motor_power_w = 30
deploy_s = 2
lift_n = 40000
travel_m = 0.75
preload_n = 30000
spring_n_per_m = 60000
damping_in_n_s_per_m = 6000
damping_out_n_s_per_m = 90000
strength_n = 120000
stop_m = 0.05
[radiator]
vacuum_cooling_w = 5000
atm_cooling_w = 7000
power_per_cooling_w = 2.5e-6
deploy_animation = "Deploy"
[evaporator]
cooling_w = 25000
[effects]
waterfall_template = "waterfall-kerolox-sustainer-1"
waterfall_module_id = "novaSkipperFX"
waterfall_controllers = ["atmosphereDepth", "random"]
[wing]
span_m = 4
root_chord_m = 2
tip_chord_m = 1
sweep_deg = 25
thickness_ratio = 0.08
max_load_pa = 20000
[wing.control]
chord_fraction = 0.3
range_deg = 15
[parachute]
min_pressure_atm = 0.04
deploy_altitude_m = 1000
canopy_area_m2 = 50
drag_coefficient = 0.8
semi_deployed_fraction = 0.02
deploy_s = 2
max_deploy_q_pa = 5000
[aero]
max_force_n = 200000"#;

    #[test]
    fn the_fixture_attitude_parts_are_defined_and_an_rcs_nozzle_burns_by_volume() {
        let c = crate::catalog::Catalog::builtin();
        let rcs = c.part("rcsBlock").and_then(|p| p.rcs.as_ref()).expect("rcsBlock has RCS");
        assert_eq!((rcs.thrust_n, rcs.isp_s, rcs.thruster_transform.as_str()), (1000.0, 230.0, "RCSthruster"));
        // One propellant of density 1 kg/L: litres a second are kg a second.
        let flows = rcs.max_volume_flows();
        assert_eq!(flows.len(), 1);
        assert_eq!(flows[0].0, "Hydrazine");
        assert!((flows[0].1 - 1000.0 / (230.0 * crate::catalog::G0)).abs() < 1e-12);
        let core = c.part("wheelCore").unwrap();
        assert!(core.command && core.seats.is_empty() && core.probe.is_some());
        assert_eq!(core.wheel.as_ref().map(|w| (w.torque_nm, w.power_w)), Some(([5000.0; 3], 250.0)));
        let g = c.part("gimbalEngine").and_then(|p| p.engine.as_ref()).and_then(|e| e.gimbal.as_ref()).unwrap();
        assert_eq!((g.range_deg, g.transform.as_str()), (5.0, "thrustTransform"));
        assert!(c.part("vacEngine").and_then(|p| p.engine.as_ref()).unwrap().gimbal.is_none());
        // An RCS block needs a thrust and an Isp to divide by.
        let d = part_with("[rcs]\nthrust_n = 0\nisp_s = 230\n[[rcs.propellant]]\nresource = \"Fuel\"\nratio = 1");
        assert_eq!(d.problems.len(), 1, "{:?}", d.problems);
    }

    #[test]
    fn what_is_declared_and_not_simulated_is_read_strictly_kept_as_written_and_leaves_the_part_usable() {
        let d = part_with(DECLARED);
        assert_eq!(d.problems, Vec::<String>::new());
        let p = &d.parts[0];
        // Every component the format lists as inert is here, kept whole,
        // as the file has them.
        let mut inert: Vec<&str> = INERT_COMPONENTS.to_vec();
        inert.sort_unstable();
        assert_eq!(p.inert.keys().map(String::as_str).collect::<Vec<_>>(), inert);
        let w = p.wheel.as_ref().expect("a reaction wheel");
        assert_eq!((w.torque_nm, w.power_w), ([5000.0; 3], 250.0));
        let r = p.rcs.as_ref().expect("RCS");
        assert_eq!((r.thrust_n, r.isp_s, r.thruster_transform.as_str()), (1000.0, 230.0, "RCSthruster"));
        assert_eq!(r.propellants.iter().map(|x| x.resource.as_str()).collect::<Vec<_>>(), vec!["Fuel"]);
        let g = p.engine.as_ref().and_then(|e| e.gimbal.as_ref()).expect("a gimbal");
        assert_eq!((g.range_deg, g.transform.as_str()), (3.0, "Gimbal"));
        // A radiator and an RTG's heat are simulated (thermal.md).
        let r = p.radiator.as_ref().expect("a radiator");
        assert_eq!((r.vacuum_w, r.atm_w, r.pump_w_per_w, r.deploy.as_ref().map(|d| d.animation.as_str())), (5000.0, 7000.0, 2.5e-6, Some("Deploy")));
        assert_eq!(r.faces, Faces::EdgeOn, "a folding one turns edge-on to the sun (THERM-2)");
        for (faces, read) in [(1, Faces::One), (2, Faces::Two)] {
            let d = part_with(&format!("[radiator]\nvacuum_cooling_w = 1\natm_cooling_w = 1\npower_per_cooling_w = 0\nfaces = {faces}"));
            assert_eq!(d.parts[0].radiator.as_ref().map(|r| r.faces), Some(read), "{:?}", d.problems);
        }
        assert_eq!(p.evaporator, Some(crate::catalog::EvaporatorDef { cooling_w: 25_000.0 }));
        for bad in ["0", "-1", "inf", "nan"] {
            let d = part_with(&format!("[evaporator]\ncooling_w = {bad}"));
            assert!(d.problems.len() == 1 && d.problems[0].contains("cooling_w"), "{bad}: {:?}", d.problems);
        }
        assert_eq!(p.inert["mystery_goo"]["initial_samples"].as_array().map(Vec::len), Some(3));
        // Every attribute the format lists as unused is here too.
        let mut unused: Vec<String> = UNUSED_ATTRIBUTES.iter().map(|a| a.to_string()).filter(|a| a != "tank_volume").collect();
        unused.sort_unstable();
        assert_eq!(p.unused.keys().cloned().collect::<Vec<_>>(), unused);
        assert_eq!(p.unused["decoupler.crossfeed"][0]["direction"].as_str(), Some("up"));
        // What the server does simulate of the part is as if the rest were
        // not there: power (power.md POW-4, POW-12, POW-13, POW-16, POW-21, POW-23).
        assert_eq!((p.seats.len(), p.battery, p.load_watts, p.generator_watts), (2, Some(100.0), 5.0, 125.0));
        assert_eq!((p.battery_max_rate, p.test_load_watts, p.light_watts), (Some(10.0), 1000.0, 50.0));
        assert_eq!(p.rtg_half_life, Some(32032.0 * SECONDS_PER_DAY));
        let solar = p.solar.as_ref().unwrap();
        assert_eq!((solar.watts, solar.tracking, solar.deploy.as_ref().map(|d| (d.animation.as_str(), d.retractable))), (60.0, true, Some(("solarpanels", false))));
        assert_eq!(p.engine.as_ref().map(|e| (e.max_thrust, e.isp)), Some((1000.0, 300.0)));
        assert_eq!(p.decoupler, Some(DecouplerDef { ejection_impulse: 10.0, explosive_node: crate::catalog::ExplosiveNode::Surface }));
        assert_eq!(p.fuel_cell.as_ref().map(|c| (c.watts, c.waste_heat_w, c.manifold.map(|m| (m.capacity, m.refill_rate)))), Some((50.0, 55.0, Some((1.5, 0.1)))));
        // A fixed panel is simulated with its attributes.
        let d = part_with("[solar]\npower_w = 60\ntracking = false\nsun_transform = \"suncatcher\"");
        let p = &d.parts[0];
        let solar = p.solar.as_ref().unwrap();
        assert_eq!((solar.watts, solar.tracking, solar.sun_transform.as_str(), solar.deploy.is_none(), p.inert.is_empty(), p.unused.is_empty()), (60.0, false, "suncatcher", true, true, true));
    }

    /// CMD-1: a store of commands is a probe core's: a part with
    /// `command = true` and no seats has one; any other part with a
    /// `[probe]` table is refused, naming file, line and column.
    #[test]
    fn a_probe_store_is_only_on_a_probe_core() {
        const PROBE: &str = "[probe]\nsas_level = 2\ncommand_capacity_bytes = 2000\ncommand_decay_bytes_per_s = 0.1667\ncommand_receive_bytes_per_s = 100\ninput_cost_bytes_per_s = 50";
        let core = part_with(&format!("command = true\n{PROBE}"));
        assert_eq!(core.problems, Vec::<String>::new());
        assert_eq!(core.parts[0].probe.as_ref().map(|p| p.capacity_bytes), Some(2000.0));
        for (what, body) in [
            ("not a command part", PROBE.to_string()),
            ("a crewed command part", format!("command = true\n[[seat]]\nconsole = \"flight\"\n{PROBE}")),
        ] {
            let d = part_with(&body);
            assert_eq!(d.problems.len(), 1, "{what}: {:?}", d.problems);
            assert!(d.problems[0].starts_with("Parts/p.toml:") && d.problems[0].contains("a [probe] store is for a probe core"), "{what}: {}", d.problems[0]);
            assert!(d.parts.is_empty(), "{what}");
        }
    }

    /// Seats are the part's in the order of their tables, each with its
    /// console or none (CREW-8).
    #[test]
    fn seats_are_read_in_order_with_their_consoles() {
        let d = part_with("[[seat]]\nconsole = \"flight\"\n[[seat]]\n[[seat]]\nconsole = \"remote\"\nremote_command_bytes_per_s = 200\n[[seat]]\nconsole = \"engineering\"");
        assert_eq!(d.problems, Vec::<String>::new());
        let seats = &d.parts[0].seats;
        assert_eq!(
            seats,
            &vec![
                SeatDef { console: Some(Console::Flight), remote_command_bytes_per_s: 0.0 },
                SeatDef { console: None, remote_command_bytes_per_s: 0.0 },
                SeatDef { console: Some(Console::Remote), remote_command_bytes_per_s: 200.0 },
                SeatDef { console: Some(Console::Engineering), remote_command_bytes_per_s: 0.0 },
            ]
        );
        assert_eq!(seats.iter().map(|s| s.console.map(Console::key)).collect::<Vec<_>>(), [Some("flight"), None, Some("remote"), Some("engineering")]);
        assert_eq!([Console::Flight, Console::Engineering, Console::Remote].map(Console::default_title), ["Pilot", "Engineer", "Pilot"]);
        // A part with no seat tables has no seats; one has at most a thousand.
        assert!(part_with("").parts[0].seats.is_empty());
        assert_eq!(part_with(&"[[seat]]\n".repeat(1000)).parts[0].seats.len(), 1000);
        let d = part_with(&"[[seat]]\n".repeat(1001));
        assert!(d.parts.is_empty() && d.problems.len() == 1 && d.problems[0].contains("at most 1000 seats"), "{:?}", d.problems);
    }

    #[test]
    fn a_wrong_declared_component_is_a_problem_like_any_other() {
        // Each case changes one line of the part above.
        let wrong: &[(&str, &str, &str, &str)] = &[
            ("an unknown key in an inert component", "gain = 1", "gain = 1\ncolour = 2", "unknown field `colour`"),
            ("a missing key", "pitch_torque_nm = 5000\n", "", "missing field `pitch_torque_nm`"),
            ("a negative torque", "yaw_torque_nm = 5000", "yaw_torque_nm = -1", "`reaction_wheel.yaw_torque_nm = -1` is not a number of at least 0"),
            ("a number that is not one", "deploy_s = 2", "deploy_s = nan", "`landing_leg.deploy_s = NaN` is not a number of at least 0"),
            ("a leg that springs at more than it bears", "preload_n = 30000", "preload_n = 130000", "`preload_n = 130000` is not below `strength_n = 120000`"),
            ("text for a number", "gain = 1", "gain = \"high\"", "invalid type: string \"high\""),
            ("RCS burning what nobody defines", "thruster_transform = \"RCSthruster\"\n[[rcs.propellant]]\nresource = \"Fuel\"", "[[rcs.propellant]]\nresource = \"Unobtainium\"", "resource \"Unobtainium\" is not defined"),
            ("RCS burning nothing", "thruster_transform = \"RCSthruster\"\n[[rcs.propellant]]\nresource = \"Fuel\"\nratio = 1", "", "the RCS has no propellant with mass"),
            ("an ion engine burning only charge", "[[ion_engine.propellant]]\nresource = \"Fuel\"", "[[ion_engine.propellant]]\nresource = \"Charge\"", "the ion engine has no propellant with mass"),
            ("an unknown engine class", "class = \"vacuum\"", "class = \"orbital\"", "unknown variant `orbital`"),
            ("an unknown explosive node", "explosive_node = \"srf\"", "explosive_node = \"side\"", "unknown variant `side`"),
            ("crossfeed of what nobody defines", "[[decoupler.crossfeed]]\nresource = \"Fuel\"", "[[decoupler.crossfeed]]\nresource = \"Unobtainium\"", "resource \"Unobtainium\" is not defined"),
            ("a negative gimbal", "range_deg = 3", "range_deg = -3", "`range_deg = -3`"),
            ("a battery that charges at nothing", "max_rate_w = 10", "max_rate_w = 0", "`max_rate_w = 0` is not a number above zero"),
            ("seats counted the old way", "[[seat]]\nconsole = \"flight\"", "crew_capacity = 2\n[[seat]]\nconsole = \"flight\"", "unknown field `crew_capacity`"),
            ("a remote seat with no rate", "remote_command_bytes_per_s = 200\n", "", "a seat with a remote console gives its `remote_command_bytes_per_s`"),
            ("a remote seat that sends nothing", "remote_command_bytes_per_s = 200", "remote_command_bytes_per_s = 0", "`remote_command_bytes_per_s = 0` is not a number above zero"),
            ("a rate on a flight seat", "console = \"flight\"", "console = \"flight\"\nremote_command_bytes_per_s = 5", "`remote_command_bytes_per_s` is for a seat with a remote console"),
            ("a rate on a plain seat", "console = \"flight\"", "remote_command_bytes_per_s = 5", "`remote_command_bytes_per_s` is for a seat with a remote console"),
            ("an unknown console", "console = \"flight\"", "console = \"helm\"", "`console = \"helm\"` is not flight, engineering or remote"),
            ("an unknown key in a seat", "console = \"flight\"", "console = \"flight\"\ncolour = 2", "unknown field `colour`"),
            ("a fixed panel that retracts", "deploy_animation = \"solarpanels\"\nretractable = false", "retractable = false", "`retractable` is for a panel with a `deploy_animation`"),
            ("faces on a folding radiator", "power_per_cooling_w = 2.5e-6", "power_per_cooling_w = 2.5e-6\nfaces = 1", "`radiator.faces` is for a fixed radiator"),
            ("a fixed radiator that does not say its faces", "power_per_cooling_w = 2.5e-6\ndeploy_animation = \"Deploy\"", "power_per_cooling_w = 2.5e-6", "a fixed [radiator] says how many `faces` it has"),
            ("a radiator with three faces", "power_per_cooling_w = 2.5e-6\ndeploy_animation = \"Deploy\"", "power_per_cooling_w = 2.5e-6\nfaces = 3", "`radiator.faces` is 1 or 2"),
            ("a generator beside an RTG", "[reaction_wheel]", "[generator]\npower_w = 1\n[reaction_wheel]", "a part has a [generator] or an [rtg], not both"),
            ("a store on a crewed part", "[reaction_wheel]", "[probe]\nsas_level = 2\ncommand_capacity_bytes = 2000\ncommand_decay_bytes_per_s = 0\ncommand_receive_bytes_per_s = 100\ninput_cost_bytes_per_s = 50\n[reaction_wheel]", "a [probe] store is for a probe core"),
            ("an RTG with a negative half-life", "half_life_days = 32032", "half_life_days = -1", "`rtg.half_life_days = -1`"),
        ];
        for (what, from, to, words) in wrong {
            assert!(DECLARED.contains(from), "{what}: the case changes the file");
            let d = part_with(&DECLARED.replacen(from, to, 1));
            assert_eq!(d.problems.len(), 1, "{what}: {:?}", d.problems);
            assert!(d.problems[0].starts_with("Parts/p.toml:") && d.problems[0].contains(words), "{what}: {}", d.problems[0]);
            assert!(d.parts.is_empty(), "{what}: a wrong definition is not used");
        }
    }

    #[test]
    fn the_part_and_its_mass_are_required_and_checked() {
        let one = |text: &str| read(&files(&[("p.toml", &format!("{text}{STRUCTURE}")), ("g.toml", GROUPS)])).problems;
        let cases = [
            ("dry_mass_kg = 1\n", "p.toml:1:1", "missing field `part`"),
            ("part = \"a\"\n", "p.toml:1:1", "missing field `dry_mass_kg`"),
            ("part = \"a\"\ndry_mass_kg = 1\n", "p.toml:1:1", "missing field `group`"),
            ("part = \"\"\ndry_mass_kg = 1\ngroup = \"c.s\"\n", "p.toml:1:8", "`part = \"\"` is not a name"),
            ("part = \"a\"\ndry_mass_kg = -3\ngroup = \"c.s\"\n", "p.toml:2:15", "`dry_mass_kg = -3`"),
            ("part = \"a\"\ndry_mass_kg = inf\ngroup = \"c.s\"\n", "p.toml:2:15", "`dry_mass_kg = inf`"),
            ("prat = \"a\"\ndry_mass_kg = 1\ngroup = \"c.s\"\n", "p.toml:1:1", "unknown field `prat`"),
            ("part = \"a\"\ndry_mass_kg = 1\ngroup = \"c\"\n", "p.toml:3:9", "group \"c\" is a category"),
            ("part = \"a\"\ndry_mass_kg = 1\ngroup = \"c.t\"\n", "p.toml:3:9", "group \"c.t\" is not declared"),
            ("", "p.toml:1:1", "missing field `part`"),
        ];
        let mut unexpected = Vec::new();
        for (text, place, words) in cases {
            let problems = one(text);
            assert_eq!(problems.len(), 1, "{text:?}: {problems:?}");
            if !problems[0].starts_with(&format!("{place}: ")) || !problems[0].contains(words) {
                unexpected.push(format!("{text:?}: {}", problems[0]));
            }
        }
        assert_eq!(unexpected, Vec::<String>::new());
    }

    #[test]
    fn a_parts_strength_is_required_and_checked() {
        let d = part_with("");
        assert_eq!(d.problems, Vec::<String>::new());
        assert_eq!(d.parts[0].structure, StructureDef { breaking_force_kn: 22.0, breaking_torque_knm: 22.0, crash_tolerance_m_s: 9.0 });
        let one = |text: &str| read(&files(&[("p.toml", &format!("part = \"a\"\ndry_mass_kg = 1\ngroup = \"c.s\"\n{text}")), ("g.toml", GROUPS)])).problems;
        let table = |force: &str, torque: &str, crash: &str| format!("[structure]\nbreaking_force_kn = {force}\nbreaking_torque_knm = {torque}\ncrash_tolerance_m_s = {crash}\n");
        let cases = [
            (String::new(), "p.toml:1:1", "missing field `structure`"),
            ("[structure]\nbreaking_force_kn = 1\nbreaking_torque_knm = 1\n".to_string(), "p.toml:4:1", "missing field `crash_tolerance_m_s`"),
            (format!("{}strength = 1\n", table("1", "1", "1")), "p.toml:8:1", "unknown field `strength`"),
            (table("0", "1", "1"), "p.toml:5:21", "`breaking_force_kn = 0` is not a number above zero"),
            (table("1", "-1", "1"), "p.toml:6:23", "`breaking_torque_knm = -1` is not a number above zero"),
            (table("1", "1", "nan"), "p.toml:7:23", "`crash_tolerance_m_s = NaN` is not a number above zero"),
        ];
        let mut unexpected = Vec::new();
        for (text, place, words) in &cases {
            let problems = one(text);
            assert_eq!(problems.len(), 1, "{text:?}: {problems:?}");
            if !problems[0].starts_with(&format!("{place}: ")) || !problems[0].contains(words) {
                unexpected.push(format!("{text:?}: {}", problems[0]));
            }
        }
        assert_eq!(unexpected, Vec::<String>::new());
    }

    #[test]
    fn a_part_defined_in_two_files_is_a_problem_naming_both() {
        let text = &format!("part = \"a\"\ndry_mass_kg = 1\ngroup = \"c.s\"\n{STRUCTURE}");
        let d = read(&files(&[("g.toml", GROUPS), ("one.toml", text), ("two.toml", text)]));
        assert_eq!(d.problems, vec!["two.toml:1:8: part \"a\" is already defined in one.toml".to_string()]);
        assert_eq!(d.parts.len(), 1);
    }

    #[test]
    fn resources_are_checked_too() {
        let text = "[[resource]]\nname = \"A\"\ndensity_kg_per_l = 1\n[[resource]]\nname = \"A\"\ndensity_kg_per_l = 2\n[[resource]]\nname = \"B\"\ndensity_kg_per_l = -1\n[[resource]]\nname = \"C\"\ndensity_kg_per_l = 1\nboiloff_per_s = -0.5\n";
        let d = read(&files(&[("r.toml", text)]));
        assert_eq!(
            d.problems,
            vec![
                "r.toml:5:8: resource \"A\" is already defined in r.toml".to_string(),
                "r.toml:9:20: `density_kg_per_l = -1` is not a number of at least 0".to_string(),
                "r.toml:13:17: `boiloff_per_s = -0.5` is not a number of at least 0".to_string(),
            ]
        );
        assert_eq!(d.resources, vec![ResourceDef { name: "A".into(), density: 1.0, fluid: true, ..Default::default() }]);
        // Boil-off is given a second or a day; the rest of what is known of
        // a resource is kept.
        let text = "[[resource]]\nname = \"H\"\nabbreviation = \"LH2\"\ndensity_kg_per_l = 0.07\nboiloff_per_day = 0.0864\nboiling_point_k = 20.3\nlatent_heat_j_per_kg = 446000\n[[resource]]\nname = \"S\"\ndensity_kg_per_l = 1\nboiloff_per_s = 1e-6\n";
        let d = read(&files(&[("r.toml", text)]));
        assert_eq!(d.problems, Vec::<String>::new());
        assert_eq!(d.resources[0], ResourceDef { name: "H".into(), abbreviation: "LH2".into(), density: 0.07, boiloff_per_second: 0.0864 / 86_400.0, boiling_point_k: 20.3, latent_heat_j_per_kg: 446_000.0, fluid: true, coolant: None });
        assert_eq!(d.resources[1].boiloff_per_second, 1e-6);
        let d = read(&files(&[("r.toml", "[[resource]]\nname = \"A\"\ndensity_kg_per_l = 1\nboiloff_per_s = 1e-6\nboiloff_per_day = 0.1\n")]));
        assert_eq!(d.problems, vec!["r.toml:5:19: a resource has `boiloff_per_s` or `boiloff_per_day`, not both".to_string()]);
        // A whole file that does not parse gives one problem and no resources.
        let d = read(&files(&[("r.toml", "[[resource]]\nname = \"A\"\ndensity_kg_per_l = 1\ncolour = \"red\"\n")]));
        assert_eq!(d.problems.len(), 1);
        assert!(d.problems[0].starts_with("r.toml:4:1: unknown field `colour`"), "{}", d.problems[0]);
        assert!(d.resources.is_empty());
        let d = read(&files(&[("r.toml", "[[resource]]\ndensity_kg_per_l = 1\n")]));
        assert!(d.problems[0].contains("missing field `name`"), "{}", d.problems[0]);
    }

    #[test]
    fn therm_7_the_coolants_figures_are_read_strictly_and_only_one_resource_has_them() {
        let resource = |name: &str, coolant: &str| format!("[[resource]]\nname = \"{name}\"\ndensity_kg_per_l = 0.5\n{coolant}\n");
        let of = |heat: &str, swing: &str, boil: &str| format!("coolant = {{ specific_heat_j_per_kg_k = {heat}, swing_k = {swing}, evaporation_j_per_kg = {boil} }}");
        let good = resource("A", &of("1000", "20", "300000"));
        let d = read(&files(&[("r.toml", &good)]));
        assert_eq!(d.problems, Vec::<String>::new());
        assert_eq!(d.resources[0].coolant, Some(CoolantDef { held_j_per_l: 10_000.0, evaporation_j_per_l: 150_000.0 }));

        for bad in ["0", "-1", "nan", "inf"] {
            for (text, key) in [
                (of(bad, "20", "300000"), "specific_heat_j_per_kg_k"),
                (of("1000", bad, "300000"), "swing_k"),
                (of("1000", "20", bad), "evaporation_j_per_kg"),
            ] {
                let column = text.find(&format!("{key} = ")).unwrap() + key.len() + 4;
                let d = read(&files(&[("r.toml", &resource("A", &text))]));
                assert_eq!(d.problems.len(), 1, "{text}: {:?}", d.problems);
                assert!(d.problems[0].starts_with(&format!("r.toml:4:{column}: `{key} = ")), "{}", d.problems[0]);
                assert!(d.resources.is_empty());
            }
        }
        // Figures whose product is no number, and a resource with no mass.
        let d = read(&files(&[("r.toml", &resource("A", &of("1e300", "1e300", "1")))]));
        assert!(d.problems[0].starts_with("r.toml:4:11: "), "{:?}", d.problems);
        let d = read(&files(&[("r.toml", &good.replace("0.5", "0"))]));
        assert!(d.problems[0].starts_with("r.toml:4:11: "), "{:?}", d.problems);
        // A second, in the same file or another.
        let second = resource("B", &of("1000", "20", "300000"));
        let d = read(&files(&[("r.toml", &format!("{good}{second}"))]));
        assert_eq!(d.problems, vec!["r.toml:8:11: the coolant is already \"A\", in r.toml: only one resource can be".to_string()]);
        let d = read(&files(&[("a.toml", &good), ("b.toml", &second)]));
        assert_eq!(d.problems, vec!["b.toml:4:11: the coolant is already \"A\", in a.toml: only one resource can be".to_string()]);
    }

    #[test]
    fn a_kerbals_mass_is_read_strictly() {
        // CREW-16: `[kerbal] mass_kg`, once, finite and not negative.
        let d = read(&files(&[("Crew/kerbal.toml", "[kerbal]\nmass_kg = 45\n")]));
        assert_eq!(d.problems, Vec::<String>::new());
        assert_eq!(d.kerbal_mass_kg, Some(45.0));
        let d = read(&files(&[("Crew/kerbal.toml", "[kerbal]\nmass_kg = -1\n")]));
        assert_eq!(d.problems, vec!["Crew/kerbal.toml:2:11: `mass_kg = -1` is not a number of at least 0".to_string()]);
        assert_eq!(d.kerbal_mass_kg, None);
        let d = read(&files(&[("Crew/kerbal.toml", "[kerbal]\nmass_kg = nan\n")]));
        assert_eq!(d.problems.len(), 1, "{:?}", d.problems);
        let d = read(&files(&[("Crew/kerbal.toml", "[kerbal]\nmass_kg = 45\nsuit_kg = 3\n")]));
        assert_eq!(d.problems.len(), 1);
        assert!(d.problems[0].starts_with("Crew/kerbal.toml:3:1: unknown field `suit_kg`"), "{}", d.problems[0]);
        let d = read(&files(&[("Crew/kerbal.toml", "[kerbal]\n")]));
        assert!(d.problems[0].contains("missing field `mass_kg`"), "{}", d.problems[0]);
        // Said twice is a problem, naming where it was said first.
        let d = read(&files(&[("a.toml", "[kerbal]\nmass_kg = 45\n"), ("b.toml", "[kerbal]\nmass_kg = 50\n")]));
        assert_eq!(d.problems, vec!["b.toml:2:11: a kerbal's mass is already given in a.toml".to_string()]);
        assert_eq!(d.kerbal_mass_kg, Some(45.0));
        // Not said at all: not a problem (the catalogue warns).
        let d = read(&files(&[("r.toml", RESOURCES)]));
        assert_eq!((d.problems.len(), d.kerbal_mass_kg), (0, None));
    }

    const NODES: &str = r#"[[attach_nodes]]
part = "tank"
nodes = [
  { id = "top", kind = "stack", position = [0.0, 0.9375, 0.0], orientation = [0.0, 1.0, 0.0], size = 1 },
  { id = "port", kind = "dock", position = [0.0, -0.2870818, 0.0], orientation = [0.0, -1.0, 0.0], size = 0 },
]
surface = { position = [0.625, 0.0, 0.0], orientation = [1.0, 0.0, 0.0], size = 1 }

[[attach_nodes.variant]]
name = "Short"
nodes = [
  { id = "top", kind = "stack", position = [0.0, 0.5, 0.0], orientation = [0.0, 1.0, 0.0], size = 1 },
  { id = "port", kind = "dock", position = [0.0, -0.2870818, 0.0], orientation = [0.0, -1.0, 0.0], size = 0 },
]
"#;

    #[test]
    fn extracted_attach_nodes_are_read_in_ksps_order_at_ksps_precision() {
        let d = read(&files(&[("nodes.toml", NODES)]));
        assert_eq!(d.problems, Vec::<String>::new());
        let set = &d.attach_nodes["tank"];
        let ids: Vec<(&str, NodeKind, i32)> = set.nodes.iter().map(|n| (n.id.as_str(), n.kind, n.size)).collect();
        assert_eq!(ids, vec![("top", NodeKind::Stack, 1), ("port", NodeKind::Dock, 0)]);
        assert_eq!(set.nodes[1].position[1], -0.2870818f32 as f64, "a node is the 32-bit number KSP holds");
        let surface = set.surface.as_ref().unwrap();
        assert_eq!((surface.id.as_str(), surface.kind, surface.position[0]), ("srfAttach", NodeKind::Surface, 0.625));
        assert_eq!(set.variants["Short"][0].position[1], 0.5);
        assert_eq!(set.variants["Short"][1], set.nodes[1]);
    }

    #[test]
    fn written_attach_nodes_read_back_exactly() {
        let mut sets = read(&files(&[("nodes.toml", NODES)])).attach_nodes;
        sets.insert("bare \"part\"".into(), NodeSet::default());
        sets.insert("odd".into(), NodeSet { nodes: vec![attach_node("a b", NodeKind::Stack, [1.0e-7, -0.1, 1.0 / 3.0], [0.0, 1.0, 0.0], -1)], ..Default::default() });
        let text = write_attach_nodes("Generated.\nDo not edit.", &sets);
        assert!(text.starts_with("# Generated.\n# Do not edit.\n"), "{text}");
        let back = read(&files(&[("out.toml", &text)]));
        assert_eq!(back.problems, Vec::<String>::new(), "{text}");
        assert_eq!(back.attach_nodes, sets);
    }

    #[test]
    fn wrong_attach_node_files_are_problems() {
        let cases = [
            (NODES.replace("kind = \"dock\", position = [0.0, -0.2870818, 0.0], orientation = [0.0, -1.0, 0.0], size = 0 },\n]\nsurface", "position = [0.0, 0.0, 0.0], orientation = [0.0, -1.0, 0.0], size = 0 },\n]\nsurface"), "an attach node has no `kind`"),
            (NODES.replace("[0.625, 0.0, 0.0]", "[nan, 0.0, 0.0]"), "a coordinate that is not a number"),
            (NODES.replace("name = \"Short\"\nnodes = [\n  { id = \"top\"", "name = \"Short\"\nnodes = [\n  { id = \"bottom\""), "does not have the part's own nodes"),
            (NODES.replace("size = 1 }\n\n", "size = 1, id = \"x\" }\n\n"), "a surface node has no `id` or `kind`"),
            (format!("{NODES}\n[[attach_nodes]]\npart = \"tank\"\n"), "the attach nodes of part \"tank\" are already given in nodes.toml"),
            (NODES.replace("size = 1 },\n  { id = \"port\", kind = \"dock\", position = [0.0, -0.2870818, 0.0], orientation = [0.0, -1.0, 0.0], size = 0 },\n]\nsurface", "size = 1, radius = 2 },\n]\nsurface"), "unknown field `radius`"),
        ];
        for (text, words) in cases {
            assert_ne!(text, NODES, "{words}: the case changes the file");
            let d = read(&files(&[("nodes.toml", &text)]));
            assert_eq!(d.problems.len(), 1, "{words}: {:?}", d.problems);
            assert!(d.problems[0].starts_with("nodes.toml:") && d.problems[0].contains(words), "{}", d.problems[0]);
        }
    }

    #[test]
    fn a_directory_is_read_whole_in_path_order_and_only_its_toml_files() {
        let dir = std::env::temp_dir().join(format!("nova-defs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Parts/Deep")).unwrap();
        std::fs::write(dir.join("Resources.toml"), RESOURCES).unwrap();
        std::fs::write(dir.join("groups.toml"), GROUPS).unwrap();
        std::fs::write(dir.join("Parts/Deep/b.toml"), format!("part = \"b\"\ngroup = \"c.s\"\ndry_mass_kg = 2\n{STRUCTURE}")).unwrap();
        std::fs::write(dir.join("Parts/a.toml"), format!("part = \"a\"\ngroup = \"c.s\"\ndry_mass_kg = 1\n{STRUCTURE}")).unwrap();
        std::fs::write(dir.join("Parts/readme.txt"), "not a definition").unwrap();
        std::fs::write(dir.join("Parts/ksp.cfg"), "PART\n{\n}\n").unwrap();
        let files = read_dir(&dir, "Data").unwrap();
        assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["Data/Parts/Deep/b.toml", "Data/Parts/a.toml", "Data/Resources.toml", "Data/groups.toml"]);
        let d = read(&files);
        assert_eq!(d.problems, Vec::<String>::new());
        assert_eq!(d.parts.iter().map(|p| (p.name.as_str(), p.file.as_str())).collect::<Vec<_>>(), vec![("b", "Data/Parts/Deep/b.toml"), ("a", "Data/Parts/a.toml")]);
        assert!(read_dir(&dir.join("nowhere"), "x").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
