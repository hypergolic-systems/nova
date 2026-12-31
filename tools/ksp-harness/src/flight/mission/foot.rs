//! How far down a vessel reaches, from the shapes of its parts. Pure.

use anyhow::{Context, Result};
use nova_scripted_client::client::SimPart;
use nova_scripted_client::math::{dot, quat_conj, quat_rotate, sub, V3};
use nova_server::catalog::Catalog;
use nova_server::meshes::ShapeKey;
use std::collections::BTreeSet;

/// The lowest point of `parts` along their root's axis, m from the root's
/// origin, up positive: what a vessel upright stands on. The legs in `out`
/// are taken for out, their feet level; every other part that unfolds, for
/// folded.
pub fn lowest(catalog: &Catalog, parts: &[SimPart], out: &BTreeSet<u32>) -> Result<f64> {
    let root = parts.iter().find(|p| p.parent == 0).or(parts.first()).context("a vessel with no parts")?;
    // KSP's part axes: +Y is up the stack.
    let up = quat_rotate(root.org_rot, [0.0, 1.0, 0.0]);
    let mut low = f64::INFINITY;
    for p in parts {
        let def = catalog.part(&p.name).with_context(|| format!("{} is no part of the catalogue", p.name))?;
        let origin = dot(sub(p.org_pos, root.org_pos), up);
        let along = quat_rotate(quat_conj(p.org_rot), up);
        let reach = |v: V3| origin + dot(v, along);
        let shape = def.shapes.get(&ShapeKey::Fixed).or(def.shapes.get(&ShapeKey::Folded)).with_context(|| format!("nothing is known of the shape of {}", p.name))?;
        low = shape.vertices.iter().map(|v| reach(*v)).fold(low, f64::min);
        if out.contains(&p.id) {
            let leg = def.leg.as_ref().and_then(|l| l.geometry.as_ref()).with_context(|| format!("nothing is known of the foot of {}", p.name))?;
            low = low.min(reach(leg.foot) - leg.sole);
        }
    }
    Ok(low)
}
