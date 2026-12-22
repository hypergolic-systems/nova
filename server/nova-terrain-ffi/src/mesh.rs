//! A patch as Unity draws it: one interleaved vertex buffer in Unity's
//! axes, with skirts hanging from its sides to cover the gap to a coarser
//! or finer neighbour.

use std::collections::HashSet;
use std::ffi::c_void;

use nova_terrain::{PatchKey, PatchMesh, Terrain, CELLS, MATERIALS};

/// A material weight of one.
pub const WHOLE: u8 = 255;

/// 48 bytes, as `PatchPool.cs` declares it to Unity.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Each material's weight: TEXCOORD0 has 0 to 3, TEXCOORD1 4 to 7.
    pub material: [u8; MATERIALS],
    /// TEXCOORD2: from the vertex to where the parent patch's surface has it.
    pub morph: [f32; 3],
    /// TEXCOORD3: half the way from the normal to the parent patch's there,
    /// of [`LEAN`]; the fourth is nothing.
    pub lean: [i8; 4],
}

/// A lean of one: Unity's SNorm8.
pub const LEAN: f32 = 127.0;

/// Something to build.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Job {
    Patch(PatchKey),
    /// The planet's volume of this number, a cave.
    Volume(u32),
}

pub enum Indices {
    Short(Vec<u16>),
    Long(Vec<u32>),
}

impl Indices {
    fn of(all: Vec<u32>, vertices: usize) -> Indices {
        if vertices <= 1 << 16 {
            Indices::Short(all.into_iter().map(|i| i as u16).collect())
        } else {
            Indices::Long(all)
        }
    }
    pub fn len(&self) -> usize {
        match self {
            Indices::Short(v) => v.len(),
            Indices::Long(v) => v.len(),
        }
    }
    /// Of each index.
    pub fn bytes(&self) -> usize {
        match self {
            Indices::Short(_) => 2,
            Indices::Long(_) => 4,
        }
    }
    pub fn as_ptr(&self) -> *const c_void {
        match self {
            Indices::Short(v) => v.as_ptr().cast(),
            Indices::Long(v) => v.as_ptr().cast(),
        }
    }
}

pub struct Built {
    pub job: Job,
    pub centre: [f64; 3],
    pub vertices: Vec<Vertex>,
    pub indices: Indices,
    pub bounds: [[f32; 3]; 2],
    pub error_m: f32,
    pub build_ms: f32,
}

impl Built {
    pub fn failed(job: Job) -> Built {
        Built { job, centre: [0.0; 3], vertices: Vec::new(), indices: Indices::Short(Vec::new()), bounds: [[0.0; 3]; 2], error_m: 0.0, build_ms: 0.0 }
    }
    pub fn bytes(&self) -> u64 {
        (std::mem::size_of_val(&self.vertices[..]) + self.indices.len() * self.indices.bytes()) as u64
    }
}

/// Body-fixed axes to Unity's.
fn swap(v: [f32; 3]) -> [f32; 3] {
    [v[0], v[2], v[1]]
}

pub fn build(terrain: &Terrain, job: Job) -> Built {
    let mesh = match job {
        Job::Patch(key) => terrain.patch(key),
        Job::Volume(i) => terrain.volume_mesh(i as usize),
    };

    let vertex = |i: usize| {
        let (n, parents) = (mesh.normals[i], mesh.morph_normals[i]);
        let lean = swap(std::array::from_fn(|c| (parents[c] - n[c]) * 0.5)).map(|c| (c * LEAN).round() as i8);
        Vertex {
            position: swap(mesh.positions[i]),
            normal: swap(n),
            material: mesh.material[i].map(|w| (w * WHOLE as f32).round() as u8),
            morph: swap(std::array::from_fn(|c| mesh.morph[i][c] - mesh.positions[i][c])),
            lean: [lean[0], lean[1], lean[2], 0],
        }
    };
    let mut vertices: Vec<Vertex> = (0..mesh.positions.len()).map(vertex).collect();
    // Ours are anticlockwise seen from the sky; Unity's front is clockwise.
    let mut indices: Vec<u32> = mesh.triangles.iter().flat_map(|t| [t[0], t[2], t[1]]).collect();
    if let Job::Patch(key) = job {
        skirt(&mesh, key.centre().map(|c| c as f32), terrain.spacing(key.level) as f32, &mut vertices, &mut indices);
    }
    let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    for v in &vertices {
        for c in 0..3 {
            // In its parent's shape, too.
            let (own, parents) = (v.position[c], v.position[c] + v.morph[c]);
            bounds[0][c] = bounds[0][c].min(own.min(parents));
            bounds[1][c] = bounds[1][c].max(own.max(parents));
        }
    }
    let indices = Indices::of(indices, vertices.len());
    Built { job, centre: mesh.centre, vertices, indices, bounds, error_m: mesh.error_m, build_ms: 0.0 }
}

fn skirt(mesh: &PatchMesh, up: [f32; 3], spacing: f32, vertices: &mut Vec<Vertex>, indices: &mut Vec<u32>) {
    const N: usize = CELLS + 1;
    // A neighbour one level coarser errs by about twice this patch's error,
    // and cuts a corner of at most a cell between two shared vertices.
    let depth = spacing + 3.0 * mesh.error_m;
    let down = swap(up.map(|c| -c * depth));
    let lower = |p: [f32; 3]| [p[0] + down[0], p[1] + down[1], p[2] + down[2]];
    // Each side in the order that has the patch on its left, seen from the
    // sky (x crossed with y points down: `nova_terrain::PatchKey`).
    let sides: [[usize; N]; 4] = [
        std::array::from_fn(|k| k * N),
        std::array::from_fn(|k| N * (N - 1) + k),
        std::array::from_fn(|k| (N - 1 - k) * N + N - 1),
        std::array::from_fn(|k| N - 1 - k),
    ];
    // Where a cave is open to the sky at a patch's side nothing hangs.
    let whole = mesh.triangles.len() == CELLS * CELLS * 2;
    let edges: HashSet<(u32, u32)> = if whole { HashSet::new() } else { mesh.triangles.iter().flat_map(|[a, b, c]| [(*a, *b), (*b, *c), (*c, *a)]).flat_map(|(a, b)| [(a, b), (b, a)]).collect() };
    for side in sides {
        let first = vertices.len() as u32;
        for top in side {
            let v = vertices[top];
            vertices.push(Vertex { position: lower(v.position), ..v });
        }
        for k in 0..CELLS {
            let (a, b) = (side[k] as u32, side[k + 1] as u32);
            if !whole && !edges.contains(&(a, b)) {
                continue;
            }
            let (c, d) = (first + k as u32, first + k as u32 + 1);
            indices.extend([a, b, c, b, d, c]);
        }
    }
}
