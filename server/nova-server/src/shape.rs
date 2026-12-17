//! Procedural shapes: parts whose size the player sets in the editor
//! (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md
//! §1 to §3).
//!
//! A definition's `[shape]` table ([`crate::defs`]) names a kind and, for
//! each dimension the kind has, its range and default ([`ShapeDef`]). The
//! dimensions a craft gives a part are configuration ([`ShapeValues`]:
//! only what the player set; the rest are the defaults), checked against
//! the ranges ([`check`]) and resolved to metres and kilograms
//! ([`resolve`]). Geometry is the server's: the attach nodes ([`nodes`]),
//! the radius along the body ([`radius_at`]), how far a point lies
//! outside it ([`excess`]).
//!
//! Origins are at the node, so that a change of dimension never moves a
//! node or another part. The Payload's origin is the centre of its bottom
//! face and its body extends along +Y; the Payload Adapter's origin is the
//! centre of its top face, its ring (drawn only) below it.

use std::collections::BTreeMap;

use crate::catalog::{AttachNode, NodeKind};
use crate::defs::{attach_node, SURFACE_NODE_ID};

/// What a shape is: which dimensions it has, and what they mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    /// A stand-in for a payload: a tapered cylinder of a set mass.
    Payload,
    /// The marker where a payload craft is mounted: a ring of a diameter.
    Adapter,
}

impl ShapeKind {
    /// The dimensions a shape of this kind has, every one required.
    pub fn keys(self) -> &'static [&'static str] {
        match self {
            ShapeKind::Payload => &PAYLOAD_KEYS,
            ShapeKind::Adapter => &ADAPTER_KEYS,
        }
    }

    /// Its name in a definition's `kind` and on the wire.
    pub fn name(self) -> &'static str {
        match self {
            ShapeKind::Payload => "payload",
            ShapeKind::Adapter => "adapter",
        }
    }
}

pub const DIAMETER: &str = "diameter_m";
pub const LENGTH: &str = "length_m";
/// A taper's length, as a fraction of the part's length (at most half).
pub const TOP_TAPER: &str = "top_taper_fraction";
/// A taper's end diameter, as a fraction of the part's diameter.
pub const TOP_END: &str = "top_taper_end_fraction";
pub const BOTTOM_TAPER: &str = "bottom_taper_fraction";
pub const BOTTOM_END: &str = "bottom_taper_end_fraction";
pub const MASS: &str = "mass_kg";

const PAYLOAD_KEYS: [&str; 7] = [DIAMETER, LENGTH, TOP_TAPER, TOP_END, BOTTOM_TAPER, BOTTOM_END, MASS];
const ADAPTER_KEYS: [&str; 1] = [DIAMETER];

/// A dimension's range and default, in the unit its key names.
#[derive(Clone, Debug, PartialEq)]
pub struct DimRange {
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

/// A part's `[shape]`: its kind and the range of each of its dimensions.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeDef {
    pub kind: ShapeKind,
    /// Exactly the kind's keys ([`ShapeKind::keys`]).
    pub dims: BTreeMap<String, DimRange>,
}

/// The dimensions a craft gives a part, by key: only those the player set;
/// the rest are the definition's defaults.
pub type ShapeValues = BTreeMap<String, f64>;

/// A Payload's dimensions, resolved: metres and kilograms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PayloadDims {
    pub diameter: f64,
    pub length: f64,
    /// The top taper's length.
    pub top_taper: f64,
    /// The diameter at the top face.
    pub top_end: f64,
    /// The bottom taper's length.
    pub bottom_taper: f64,
    /// The diameter at the bottom face.
    pub bottom_end: f64,
    pub mass: f64,
}

/// A shape, resolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Payload(PayloadDims),
    Adapter { diameter: f64 },
}

/// The stock sizes of attach node, by diameter (KSP's `size` 0 to 6).
const NODE_DIAMETERS: [f64; 7] = [0.625, 1.25, 2.5, 3.75, 5.0, 7.5, 10.0];

/// Whether these values may be given a part of this shape: every key one
/// of its dimensions, every value a number within its range. `Err` says
/// what is wrong, naming the dimension.
pub fn check(def: &ShapeDef, values: &ShapeValues) -> Result<(), String> {
    for (key, value) in values {
        let Some(range) = def.dims.get(key) else {
            return Err(format!("this part has no dimension `{key}`"));
        };
        if !(value.is_finite() && *value >= range.min && *value <= range.max) {
            return Err(format!("`{key}` = {value} is not within {} to {}", range.min, range.max));
        }
    }
    Ok(())
}

/// The shape these values give, the defaults for what they leave out. A
/// value that [`check`] would refuse is taken as its default (unknown,
/// not a number) or held to its range, so that this never fails.
pub fn resolve(def: &ShapeDef, values: &ShapeValues) -> Shape {
    let dim = |key: &str| -> f64 {
        let Some(range) = def.dims.get(key) else { return 0.0 };
        match values.get(key) {
            Some(v) if v.is_finite() => v.clamp(range.min, range.max),
            _ => range.default,
        }
    };
    match def.kind {
        ShapeKind::Payload => {
            let (diameter, length) = (dim(DIAMETER), dim(LENGTH));
            Shape::Payload(PayloadDims {
                diameter,
                length,
                top_taper: dim(TOP_TAPER).min(0.5) * length,
                top_end: dim(TOP_END).min(1.0) * diameter,
                bottom_taper: dim(BOTTOM_TAPER).min(0.5) * length,
                bottom_end: dim(BOTTOM_END).min(1.0) * diameter,
                mass: dim(MASS),
            })
        }
        ShapeKind::Adapter => Shape::Adapter { diameter: dim(DIAMETER) },
    }
}

/// Every dimension of the shape these values give, by key, defaults
/// included: what [`resolve`] reads, held to its range. What the client is
/// sent to build the part from.
pub fn resolved_values(def: &ShapeDef, values: &ShapeValues) -> ShapeValues {
    def.dims
        .iter()
        .map(|(key, range)| {
            let v = match values.get(key) {
                Some(v) if v.is_finite() => v.clamp(range.min, range.max),
                _ => range.default,
            };
            (key.clone(), v)
        })
        .collect()
}

/// The stock diameter of a size of attach node, m: what the player reads
/// a node's size as. A size beyond stock's is held to the nearest of them.
pub fn node_diameter(size: i32) -> f64 {
    NODE_DIAMETERS[usize::try_from(size).unwrap_or(0).min(NODE_DIAMETERS.len() - 1)]
}

/// The size of attach node for a face of this diameter: the index of the
/// nearest stock size (0.625 m is 0, 10 m is 6).
pub fn node_size(diameter: f64) -> i32 {
    let mut best = 0;
    for (i, d) in NODE_DIAMETERS.iter().enumerate() {
        if (diameter - d).abs() < (diameter - NODE_DIAMETERS[best]).abs() {
            best = i;
        }
    }
    best as i32
}

/// The attach nodes of a shape at its definition's defaults: the stack
/// nodes, and the surface node if it has one. Both are at the origin, so
/// no dimension moves them; only their size follows the dimensions.
pub fn nodes(def: &ShapeDef) -> (Vec<AttachNode>, Option<AttachNode>) {
    nodes_of(&resolve(def, &ShapeValues::new()))
}

/// The attach nodes of a resolved shape ([`nodes`]).
pub fn nodes_of(shape: &Shape) -> (Vec<AttachNode>, Option<AttachNode>) {
    match shape {
        Shape::Payload(p) => {
            // The bottom face: the bottom taper's end, if it has one.
            let face = if p.bottom_taper > 0.0 { p.bottom_end } else { p.diameter };
            let size = node_size(face);
            let down = [0.0, -1.0, 0.0];
            (
                vec![attach_node("bottom", NodeKind::Stack, [0.0; 3], down, size)],
                Some(attach_node(SURFACE_NODE_ID, NodeKind::Surface, [0.0; 3], down, size)),
            )
        }
        Shape::Adapter { diameter } => (vec![attach_node("top", NodeKind::Stack, [0.0; 3], [0.0, 1.0, 0.0], node_size(*diameter))], None),
    }
}

/// Segments of a ring of a procedural part's shape for the air.
const AERO_SEGMENTS: usize = 48;

/// The ring the client draws a Payload Adapter as, below its top face, m
/// (`plugins/Nova.Client/Shapes.cs`, `AdapterThickness`).
pub const ADAPTER_THICKNESS: f64 = 0.05;

/// A procedural part's shape for the air, in its axes, from its dimensions
/// (the arguments as [`resolve`] takes them): the Payload's cylinder and
/// tapers as closed frusta, the Adapter's ring as a short closed tube, as
/// the client draws them. A procedural part's catalogue shape is never
/// used.
pub fn aero_mesh(def: &ShapeDef, dims: &ShapeValues) -> nova_aero::geometry::PartShape {
    // (radius, height) from the bottom up; a radius of 0 is a pole.
    let profile: Vec<(f64, f64)> = match resolve(def, dims) {
        Shape::Payload(p) => {
            let r = p.diameter / 2.0;
            let mut profile = vec![(if p.bottom_taper > 0.0 { p.bottom_end / 2.0 } else { r }, 0.0)];
            if p.bottom_taper > 0.0 {
                profile.push((r, p.bottom_taper));
            }
            if p.top_taper > 0.0 && p.length - p.top_taper > p.bottom_taper {
                profile.push((r, p.length - p.top_taper));
            }
            profile.push((if p.top_taper > 0.0 { p.top_end / 2.0 } else { r }, p.length));
            profile
        }
        Shape::Adapter { diameter } => vec![(diameter / 2.0, -ADAPTER_THICKNESS), (diameter / 2.0, 0.0)],
    };
    if profile.iter().all(|(r, _)| *r <= 0.0) || profile.windows(2).all(|w| w[0].1 >= w[1].1) {
        return nova_aero::geometry::PartShape::default();
    }
    nova_aero::geometry::revolve(&profile, AERO_SEGMENTS)
}

/// The Payload's radius at height `y` above its bottom face; `None` off
/// its length.
pub fn radius_at(p: &PayloadDims, y: f64) -> Option<f64> {
    if !(y >= 0.0 && y <= p.length) {
        return None;
    }
    let r = p.diameter / 2.0;
    let top_start = p.length - p.top_taper;
    Some(if p.bottom_taper > 0.0 && y < p.bottom_taper {
        let end = p.bottom_end / 2.0;
        end + (r - end) * (y / p.bottom_taper)
    } else if p.top_taper > 0.0 && y > top_start {
        let end = p.top_end / 2.0;
        r + (end - r) * ((y - top_start) / p.top_taper)
    } else {
        r
    })
}

/// How far a point (in the part's axes) lies outside the Payload, metres;
/// 0 inside or on it. The Payload is a solid of revolution about +Y whose
/// profile, in (distance from the axis, height), is convex: outside it,
/// the distance is the nearest of the profile's edges.
pub fn excess(p: &PayloadDims, corner: [f64; 3]) -> f64 {
    let [x, y, z] = corner;
    let r = x.hypot(z);
    if let Some(radius) = radius_at(p, y) {
        if r <= radius {
            return 0.0;
        }
    }
    let half = p.diameter / 2.0;
    let bottom = if p.bottom_taper > 0.0 { p.bottom_end / 2.0 } else { half };
    let top = if p.top_taper > 0.0 { p.top_end / 2.0 } else { half };
    let profile = [
        (0.0, 0.0),
        (bottom, 0.0),
        (half, p.bottom_taper),
        (half, p.length - p.top_taper),
        (top, p.length),
        (0.0, p.length),
    ];
    let mut nearest = f64::INFINITY;
    for i in 0..profile.len() {
        let (a, b) = (profile[i], profile[(i + 1) % profile.len()]);
        nearest = nearest.min(segment_distance((r, y), a, b));
    }
    nearest
}

/// Distance from a point to a segment, in a plane.
fn segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::{self, SourceFile};

    /// The Payload's shape as its shipped definition states it.
    fn payload_def() -> ShapeDef {
        let files = [
            SourceFile { path: "Parts/groups.toml".into(), text: include_str!("../../../data/Parts/groups.toml").into() },
            SourceFile { path: "Parts/Nova/NovaPayload.toml".into(), text: include_str!("../../../data/Parts/Nova/NovaPayload.toml").into() },
        ];
        let read = defs::read(&files);
        assert_eq!(read.problems, Vec::<String>::new());
        read.parts[0].shape.clone().expect("the Payload has a shape")
    }

    #[test]
    fn defaults_resolve_to_the_designed_payload() {
        let d = payload_def();
        let Shape::Payload(p) = resolve(&d, &ShapeValues::new()) else { panic!() };
        assert_eq!((p.diameter, p.length, p.mass, p.top_taper, p.bottom_taper), (2.5, 4.0, 2000.0, 0.0, 0.0));
    }

    #[test]
    fn a_value_outside_its_range_or_an_unknown_key_is_refused() {
        let d = payload_def();
        assert!(check(&d, &[("length_m".into(), 20.5)].into()).unwrap_err().contains("length_m"));
        assert!(check(&d, &[("radius_m".into(), 1.0)].into()).is_err());
        assert!(check(&d, &[("mass_kg".into(), f64::NAN)].into()).is_err());
    }

    #[test]
    fn the_radius_follows_the_tapers() {
        let p = PayloadDims { diameter: 2.0, length: 4.0, top_taper: 1.0, top_end: 1.0, bottom_taper: 0.0, bottom_end: 2.0, mass: 1.0 };
        assert_eq!(radius_at(&p, 0.0), Some(1.0));
        assert_eq!(radius_at(&p, 3.5), Some(0.75));
        assert_eq!(radius_at(&p, 4.0), Some(0.5));
        assert_eq!(radius_at(&p, 4.01), None);
    }

    #[test]
    fn excess_is_zero_inside_and_the_distance_outside() {
        let p = PayloadDims { diameter: 2.0, length: 4.0, top_taper: 0.0, top_end: 2.0, bottom_taper: 0.0, bottom_end: 2.0, mass: 1.0 };
        assert_eq!(excess(&p, [0.5, 1.0, 0.5]), 0.0);
        assert!((excess(&p, [1.5, 1.0, 0.0]) - 0.5).abs() < 1e-9);
        assert!((excess(&p, [0.0, 4.25, 0.0]) - 0.25).abs() < 1e-9);
    }

    /// Decision 2: a procedural part's shape for the air is its
    /// dimensions', as the client draws it.
    #[test]
    fn the_aero_mesh_is_the_shape_the_dimensions_give() {
        let d = payload_def();
        let shape = aero_mesh(&d, &ShapeValues::new());
        let (lo, hi) = shape.bounds().unwrap();
        // The default Payload: 2.5 m across, 4 m long, from its bottom face up.
        let close = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9);
        assert!(close(lo, [-1.25, 0.0, -1.25]) && close(hi, [1.25, 4.0, 1.25]), "{lo:?}..{hi:?}");
        // A pointed top taper: the top is a pole.
        let tapered: ShapeValues = [(TOP_TAPER.to_string(), 0.5), (TOP_END.to_string(), 0.0)].into();
        let shape = aero_mesh(&d, &tapered);
        let top: Vec<_> = shape.vertices.iter().filter(|v| (v[1] - 4.0).abs() < 1e-9).collect();
        assert_eq!(top, vec![&[0.0, 4.0, 0.0]]);
        // The adapter: a ring of its diameter below its top face.
        let adapter = ShapeDef { kind: ShapeKind::Adapter, dims: [(DIAMETER.to_string(), DimRange { min: 0.5, max: 5.0, default: 1.25 })].into() };
        let (lo, hi) = aero_mesh(&adapter, &ShapeValues::new()).bounds().unwrap();
        assert!(close(lo, [-0.625, -ADAPTER_THICKNESS, -0.625]) && close(hi, [0.625, 0.0, 0.625]), "{lo:?}..{hi:?}");
    }

    #[test]
    fn node_sizes_are_the_nearest_stock_size() {
        assert_eq!([0.3125, 0.625, 1.25, 2.0, 3.75, 10.0].map(node_size), [0, 0, 1, 2, 3, 6]);
    }
}
