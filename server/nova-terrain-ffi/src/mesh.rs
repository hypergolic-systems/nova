//! A patch as Unity draws it: one interleaved vertex buffer in Unity's
//! axes, with skirts hanging from its sides to cover the gap to a coarser
//! or finer neighbour.

use nova_terrain::math::smoothstep;
use nova_terrain::{PatchKey, PatchMesh, Terrain, CELLS, MATERIALS, ROCK};

/// A material weight of one.
pub const WHOLE: u8 = 255;

/// 48 bytes, as `PatchPool.cs` declares it to Unity.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// The materials' colours mixed, sRGB; alpha 255. For stock's shaders,
    /// until Nova's own is drawn with: that one needs only the weights.
    pub colour: [u8; 4],
    /// Each material's weight: TEXCOORD0 has 0 to 3, TEXCOORD1 4 to 7.
    pub material: [u8; MATERIALS],
    /// TEXCOORD2: from the vertex to where the parent patch's surface has it.
    pub morph: [f32; 3],
}

pub struct Built {
    pub key: PatchKey,
    pub centre: [f64; 3],
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
    pub bounds: [[f32; 3]; 2],
    pub error_m: f32,
    pub build_ms: f32,
}

impl Built {
    pub fn failed(key: PatchKey) -> Built {
        Built { key, centre: [0.0; 3], vertices: Vec::new(), indices: Vec::new(), bounds: [[0.0; 3]; 2], error_m: 0.0, build_ms: 0.0 }
    }
    pub fn bytes(&self) -> u64 {
        (std::mem::size_of_val(&self.vertices[..]) + std::mem::size_of_val(&self.indices[..])) as u64
    }
}

/// Body-fixed axes to Unity's.
fn swap(v: [f32; 3]) -> [f32; 3] {
    [v[0], v[2], v[1]]
}

fn srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let c = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (c * 255.0).round() as u8
}

pub fn build(terrain: &Terrain, key: PatchKey) -> Built {
    let mesh = terrain.patch(key);
    let planet = terrain.planet();
    let spacing = terrain.spacing(key.level) as f32;
    let up = key.centre().map(|c| c as f32);
    const N: usize = CELLS + 1;
    let surface = mesh.positions.len() == N * N;

    let vertex = |i: usize| {
        let material = mesh.material[i];
        // Steep ground is bare rock, as in the viewer's pictures.
        let n = mesh.normals[i];
        let rock = smoothstep(0.86, 0.68, (n[0] * up[0] + n[1] * up[1] + n[2] * up[2]) as f64) as f32;
        let colour = |c: usize| {
            let ground: f32 = material.iter().zip(&planet.palette).map(|(w, p)| w * p[c]).sum();
            srgb(ground * (1.0 - rock) + planet.palette[ROCK][c] * rock)
        };
        Vertex {
            position: swap(mesh.positions[i]),
            normal: swap(n),
            colour: [colour(0), colour(1), colour(2), 255],
            material: material.map(|w| (w * WHOLE as f32).round() as u8),
            morph: swap(std::array::from_fn(|c| mesh.morph[i][c] - mesh.positions[i][c])),
        }
    };
    let mut vertices: Vec<Vertex> = (0..mesh.positions.len()).map(vertex).collect();
    // Ours are anticlockwise seen from the sky; Unity's front is clockwise.
    let mut indices: Vec<u16> = mesh.triangles.iter().flat_map(|t| [t[0], t[2], t[1]]).map(|i| i as u16).collect();
    if surface {
        skirt(&mesh, up, spacing, &mut vertices, &mut indices);
    }
    let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    for v in &vertices {
        for c in 0..3 {
            bounds[0][c] = bounds[0][c].min(v.position[c]);
            bounds[1][c] = bounds[1][c].max(v.position[c]);
        }
    }
    Built { key, centre: mesh.centre, vertices, indices, bounds, error_m: mesh.error_m, build_ms: 0.0 }
}

fn skirt(mesh: &PatchMesh, up: [f32; 3], spacing: f32, vertices: &mut Vec<Vertex>, indices: &mut Vec<u16>) {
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
    for side in sides {
        let first = vertices.len() as u16;
        for top in side {
            let v = vertices[top];
            vertices.push(Vertex { position: lower(v.position), ..v });
        }
        for k in 0..CELLS {
            let (a, b) = (side[k] as u16, side[k + 1] as u16);
            let (c, d) = (first + k as u16, first + k as u16 + 1);
            indices.extend([a, b, c, b, d, c]);
        }
    }
}
