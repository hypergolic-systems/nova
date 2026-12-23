//! Lava for Unity: figures to draw a patch's mesh again with, and the
//! streams' middle lines for what is seen from too far off for a mesh.

use nova_terrain::lava::Age;
use nova_terrain::{LavaVertex, PatchKey, Terrain, CELLS};

use crate::{with, Handle};

/// What flows at a vertex, 48 bytes: `nova_terrain::LavaVertex` with its
/// direction in Unity's axes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NtLavaVertex {
    pub flow: [f32; 3],
    pub speed_m_s: f32,
    pub along_m: f32,
    pub travel_s: f32,
    pub across_m: f32,
    pub edge_m: f32,
    pub share: f32,
    pub crust: f32,
    pub parents_edge_m: f32,
    pub parents_share: f32,
}

/// A mesh's lava. `vertices` has one for each of the mesh's own vertices,
/// skirts too, in the same order; `indices` are those of the mesh's
/// triangles, three to each, that have lava on them.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LavaView {
    pub vertices: *const NtLavaVertex,
    pub indices: *const u16,
    pub vertex_count: u32,
    pub index_count: u32,
}

/// A point of a live stream's middle line, 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NtLavaNode {
    /// A unit vector, body-fixed.
    pub direction: [f64; 3],
    /// The lava's surface above the radius, m.
    pub level_m: f64,
    /// Half its width, m, whether it is `gone` or not.
    pub half_width_m: f32,
    pub speed_m_s: f32,
    pub crust: f32,
    pub along_m: f32,
    pub travel_s: f32,
    /// Points of one stream have one number and follow one another down it.
    pub stream: u32,
    /// 1 for the last point of a stream that ends in the sea.
    pub enters_sea: u32,
    /// [`IS_LAKE`] and [`IS_GONE`], added.
    pub marks: u32,
}

/// Of the lava lake, not of a stream: where it is and how wide do not depend
/// on edits.
pub const IS_LAKE: u32 = 1;
/// An edit has dug the lava away there, or buried it.
pub const IS_GONE: u32 = 2;

#[derive(Default)]
pub struct Flow {
    pub vertices: Vec<NtLavaVertex>,
    pub indices: Vec<u16>,
}

/// The lava on a patch whose mesh, skirts and all, is drawn by `triangles`.
pub fn flow(terrain: &Terrain, key: PatchKey, triangles: &[u16]) -> Option<Flow> {
    const N: usize = CELLS + 1;
    let lava = terrain.patch_lava(key)?;
    let vertex = |v: &LavaVertex| NtLavaVertex {
        flow: [v.flow[0], v.flow[2], v.flow[1]],
        speed_m_s: v.speed_m_s,
        along_m: v.along_m,
        travel_s: v.travel_s,
        across_m: v.across_m,
        edge_m: v.edge_m,
        share: v.share,
        crust: v.crust,
        parents_edge_m: v.parents_edge_m,
        parents_share: v.parents_share,
    };
    let top = lava.iter().map(vertex);
    let vertices: Vec<NtLavaVertex> = top.chain(crate::mesh::hems().into_iter().flatten().map(|i| vertex(&lava[i]))).collect();
    debug_assert_eq!(lava.len(), N * N);
    let hot = |i: &u16| vertices[*i as usize].edge_m > 0.0 || vertices[*i as usize].parents_edge_m > 0.0;
    let indices = triangles.chunks_exact(3).filter(|t| t.iter().any(hot)).flatten().copied().collect();
    Some(Flow { vertices, indices })
}

/// The lava on a mesh from `nt_poll`, or beside it within 60 m
/// (`nova_terrain::lava::LIT_M`), whose light falls on it: it may have no
/// `indices` then. False: there is none, or no such mesh. The memory is the mesh's, and goes with it ([`crate::nt_release`]).
///
/// # Safety
/// `h` as from `nt_open`; `out` null or writable.
#[no_mangle]
pub unsafe extern "C" fn nt_mesh_lava(h: *const Handle, mesh_id: u64, out: *mut LavaView) -> bool {
    with(h, false, |h| {
        let out = out.as_mut()?;
        *out = h.queue.lava(mesh_id)?;
        Some(true)
    })
}

/// The points of the planet's live streams, stream after stream, the lake's
/// among them.
fn nodes(terrain: &Terrain) -> Vec<NtLavaNode> {
    let Some(lava) = terrain.lava() else { return Vec::new() };
    let live: Vec<_> = lava.streams().iter().filter(|s| s.age == Age::Live).collect();
    let widest = |s: &nova_terrain::lava::Stream| s.nodes.iter().map(|n| n.wide_m).fold(0.0, f64::max);
    let lake = (0..live.len()).max_by(|a, b| widest(live[*a]).total_cmp(&widest(live[*b])));
    let mut out = Vec::new();
    for (stream, s) in live.iter().enumerate() {
        for (k, p) in s.nodes.iter().enumerate() {
            let direction = lava.direction(p.at);
            let gone = terrain.lava_left(direction, p.level_m, 0.0) < 0.0;
            out.push(NtLavaNode {
                direction,
                level_m: p.level_m,
                half_width_m: p.wide_m as f32,
                speed_m_s: p.speed_m_s as f32,
                crust: p.crust as f32,
                along_m: p.along_m as f32,
                travel_s: p.travel_s as f32,
                stream: stream as u32,
                enters_sea: (s.to_sea && k + 1 == s.nodes.len()) as u32,
                marks: if Some(stream) == lake { IS_LAKE } else { 0 } + if gone { IS_GONE } else { 0 },
            });
        }
    }
    out
}

/// The middle lines of the planet's live streams, the lava lake's among them,
/// stream after stream. Writes at most `capacity` and returns how many there
/// are: 0 for a planet with no lava. Of the edits given last once
/// [`crate::nt_is_made`].
///
/// # Safety
/// `h` as from `nt_open`; `out` null, or room for `capacity`.
#[no_mangle]
pub unsafe extern "C" fn nt_lava_nodes(h: *const Handle, out: *mut NtLavaNode, capacity: u32) -> u32 {
    with(h, 0, |h| {
        let all = nodes(&h.queue.terrain());
        if !out.is_null() {
            std::ptr::copy_nonoverlapping(all.as_ptr(), out, all.len().min(capacity as usize));
        }
        Some(all.len() as u32)
    })
}

/// How far places on the lava lake are from where the edits took its lava
/// away, m, less than 0 where it is gone: `side` rows of `side` over a square
/// about `middle` (a unit vector, body-fixed), `half_m` each way, along `east`
/// in a row and `north` from row to row. False, and nothing written, where
/// the lake is whole. Of the edits [`nt_lava_nodes`] is of.
///
/// # Safety
/// `h` as from `nt_open`; `middle`, `east` and `north` null or three numbers
/// each; `out` null, or room for `side` times `side`.
#[no_mangle]
pub unsafe extern "C" fn nt_lava_lake(h: *const Handle, middle: *const [f64; 3], east: *const [f64; 3], north: *const [f64; 3], half_m: f64, side: u32, out: *mut f32) -> bool {
    with(h, false, |h| {
        let (middle, east, north) = (middle.as_ref()?, east.as_ref()?, north.as_ref()?);
        if out.is_null() || !(2..=1024).contains(&side) || !(half_m > 0.0) {
            return None;
        }
        let all = h.queue.terrain().lake_left(*middle, *east, *north, half_m, side as usize)?;
        std::ptr::copy_nonoverlapping(all.as_ptr(), out, all.len());
        Some(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_terrain::{recipe, Edit, EditShape};

    /// An edit takes lava away where it is and moves nothing else: least of
    /// all the lake, wherever it falls.
    #[test]
    fn an_edit_takes_lava_away_and_moves_none() {
        let bare = nodes(&Terrain::new(recipe::kerbin(), Vec::new()));
        let lake: Vec<_> = bare.iter().filter(|n| n.marks & IS_LAKE != 0).copied().collect();
        assert!(!lake.is_empty() && lake.len() < bare.len() && lake.iter().all(|n| n.stream == lake[0].stream));
        assert!(bare.iter().all(|n| n.marks & IS_GONE == 0 && (n.stream == lake[0].stream) == (n.marks & IS_LAKE != 0)));
        assert!(bare.iter().filter(|n| n.marks & IS_LAKE == 0).all(|n| n.half_width_m < lake[0].half_width_m));
        for at in [lake[0], lake[lake.len() - 1], bare[bare.len() / 3]] {
            for shape in [EditShape::Crater { radius_m: 120.0, depth_m: 25.0 }, EditShape::Mound { radius_m: 120.0, height_m: 25.0 }] {
                let edit = Edit { id: 1, dir: at.direction, shape };
                let now = nodes(&Terrain::new(recipe::kerbin(), vec![edit]));
                assert_eq!(now.len(), bare.len());
                let mut gone = 0;
                for (was, now) in bare.iter().zip(&now) {
                    assert_eq!(*was, NtLavaNode { marks: now.marks & !IS_GONE, ..*now }, "moved by {shape:?}");
                    let away = (0..3).map(|c| (was.direction[c] - at.direction[c]).powi(2)).sum::<f64>().sqrt() * 600_000.0;
                    if now.marks & IS_GONE != 0 {
                        gone += 1;
                        assert!(away <= edit.reach_m(), "gone {away} m from {shape:?}");
                    } else {
                        assert!(away > 40.0, "still there {away} m from the middle of {shape:?}");
                    }
                }
                assert!(gone > 0);
            }
        }
    }
}
