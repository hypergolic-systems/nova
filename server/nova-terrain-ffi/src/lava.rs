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
    /// Half its width, m; 0 where an edit has dug the lava away or buried it.
    pub half_width_m: f32,
    pub speed_m_s: f32,
    pub crust: f32,
    pub along_m: f32,
    pub travel_s: f32,
    /// Points of one stream have one number and follow one another down it.
    pub stream: u32,
    /// 1 for the last point of a stream that ends in the sea.
    pub enters_sea: u32,
    pub _pad: u32,
}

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

/// The middle lines of the planet's live streams, the lava lake's among them,
/// stream after stream. Writes at most `capacity` and returns how many there
/// are: 0 for a planet with no lava.
///
/// # Safety
/// `h` as from `nt_open`; `out` null, or room for `capacity`.
#[no_mangle]
pub unsafe extern "C" fn nt_lava_nodes(h: *const Handle, out: *mut NtLavaNode, capacity: u32) -> u32 {
    with(h, 0, |h| {
        let terrain = h.queue.terrain();
        let lava = terrain.lava()?;
        let live = lava.streams().iter().filter(|s| s.age == Age::Live);
        let mut n = 0u32;
        for (stream, s) in live.enumerate() {
            for (k, p) in s.nodes.iter().enumerate() {
                if !out.is_null() && n < capacity {
                    let direction = lava.direction(p.at);
                    let there = terrain.moved_m(direction, p.level_m, 0.0) <= nova_terrain::lava::MOVED_M;
                    out.add(n as usize).write(NtLavaNode {
                        direction,
                        level_m: p.level_m,
                        half_width_m: if there { p.wide_m as f32 } else { 0.0 },
                        speed_m_s: p.speed_m_s as f32,
                        crust: p.crust as f32,
                        along_m: p.along_m as f32,
                        travel_s: p.travel_s as f32,
                        stream: stream as u32,
                        enters_sea: (s.to_sea && k + 1 == s.nodes.len()) as u32,
                        _pad: 0,
                    });
                }
                n += 1;
            }
        }
        Some(n)
    })
}
