//! The reader against files whose every value is known: `hierarchy.mu`,
//! written by Nova's own writer (`tests/fixtures/make.py`, which these
//! tests restate), and files built here byte by byte after `PartReader.cs`.
//!
//! The model files are the meshes of the aerodynamic shape (AERO-3): what
//! is read here is what the voxels are made of.

use ksp_mu::{read, Collider, ColliderShape, Mesh, Model, MAX_DEPTH};

const HIERARCHY: &[u8] = include_bytes!("fixtures/hierarchy.mu");

fn hierarchy() -> Model {
    read(HIERARCHY).expect("hierarchy.mu reads")
}

const H: f32 = std::f32::consts::FRAC_1_SQRT_2;

fn cube() -> Mesh {
    Mesh {
        vertices: vec![
            [-0.5, -0.5, -0.5],
            [0.5, -0.5, -0.5],
            [0.5, 0.5, -0.5],
            [-0.5, 0.5, -0.5],
            [-0.5, -0.5, 0.5],
            [0.5, -0.5, 0.5],
            [0.5, 0.5, 0.5],
            [-0.5, 0.5, 0.5],
        ],
        // The first submesh's six triangles, then the second's.
        triangles: vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [3, 6, 2],
            [3, 7, 6],
            [1, 2, 6],
            [1, 6, 5],
            [0, 4, 7],
            [0, 7, 3],
        ],
    }
}

/// AERO-3: every name, transform, triangle and collider of the file, and
/// its tree, as `make.py` wrote them.
#[test]
fn reads_what_nova_s_writer_wrote() {
    let m = hierarchy();
    assert_eq!(m.version, 4);
    assert_eq!(m.objects.len(), 4);
    let names: Vec<&str> = m.objects.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["root", "a", "b", "b"]);
    let parents: Vec<Option<u32>> = m.objects.iter().map(|o| o.parent).collect();
    assert_eq!(parents, [None, Some(0), Some(1), Some(0)]);
    let children: Vec<&[u32]> = m.objects.iter().map(|o| o.children.as_slice()).collect();
    assert_eq!(children, [&[1, 3][..], &[2], &[], &[]]);

    let root = &m.objects[0];
    assert_eq!(root.position, [10.0, 20.0, 30.0]);
    assert_eq!(root.rotation, [0.0, 0.0, H, H]);
    assert_eq!(root.scale, [2.0, 2.0, 2.0]);
    assert_eq!((root.tag.as_str(), root.layer), ("", 0));
    assert!(
        root.mesh.is_none()
            && !root.renderer
            && root.skinned.is_none()
            && root.colliders.is_empty()
    );

    let a = &m.objects[1];
    assert_eq!(a.position, [1.0, 2.0, 3.0]);
    assert_eq!(a.rotation, [H, 0.0, 0.0, H]);
    assert_eq!(a.scale, [1.0, 2.0, 3.0]);
    assert_eq!((a.tag.as_str(), a.layer), ("Untagged", 1));
    assert_eq!(a.mesh.as_ref(), Some(&cube()));
    assert!(a.renderer);
    assert!(a.skinned.is_none());
    let tetra = Mesh {
        vertices: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ],
        triangles: vec![[0, 1, 2], [0, 3, 1], [0, 2, 3], [1, 3, 2]],
    };
    assert_eq!(
        a.colliders,
        [
            // Non-convex in the file; KSP makes it convex, and so a mesh
            // collider is only ever a mesh here.
            Collider {
                trigger: false,
                shape: ColliderShape::Mesh(tetra)
            },
            Collider {
                trigger: true,
                shape: ColliderShape::Box {
                    center: [0.1, 0.2, 0.3],
                    size: [1.0, 2.0, 3.0]
                }
            },
            Collider {
                trigger: false,
                shape: ColliderShape::Sphere {
                    center: [0.0, 1.0, 0.0],
                    radius: 0.75
                }
            },
            Collider {
                trigger: false,
                shape: ColliderShape::Capsule {
                    center: [0.0, 0.0, -0.5],
                    radius: 0.25,
                    height: 1.5,
                    direction: 2
                },
            },
        ]
    );

    let ab = &m.objects[2];
    assert_eq!(ab.position, [0.5, -1.0, 0.25]);
    assert_eq!(ab.rotation, [0.0, H, 0.0, H]);
    assert_eq!(ab.scale, [-1.0, 1.0, 0.5]);
    assert_eq!(
        ab.mesh.as_ref(),
        Some(&Mesh {
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            triangles: vec![[0, 1, 2]]
        })
    );
    assert!(!ab.renderer && ab.colliders.is_empty());

    let b = &m.objects[3];
    assert_eq!(b.position, [0.0, 0.0, -2.0]);
    assert_eq!(b.rotation, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(b.scale, [1.0, 1.0, 1.0]);
    assert!(b.mesh.is_none() && b.colliders.is_empty());
}

fn close(a: [[f64; 4]; 3], b: [[f64; 4]; 3]) -> bool {
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(x, y)| (x - y).abs() <= 1e-12)
}

/// AERO-3: a mesh is placed in the part by its objects' transforms, from
/// the object up to the model's root, the root's own transform left out.
#[test]
fn paths_and_transforms_compose() {
    let m = hierarchy();
    for i in 0..m.objects.len() as u32 {
        assert_eq!(m.object(&m.path(i)).map(|(j, _)| j), Some(i), "object {i}");
    }
    assert_eq!(m.path(2), [0, 0]);
    assert_eq!(m.path(3), [1]);
    assert!(m.object(&[2]).is_none());
    assert!(m.object(&[0, 0, 0]).is_none());

    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    // The root has a transform of its own; it does not enter.
    assert!(close(m.to_root(0), identity));
    // a: 90 degrees about x, scale (1, 2, 3), at (1, 2, 3).
    let a = [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, -3.0, 2.0],
        [0.0, 2.0, 0.0, 3.0],
    ];
    assert!(close(m.to_root(1), a), "{:?}", m.to_root(1));
    // b under a: 90 degrees about y, scale (-1, 1, 0.5), at (0.5, -1, 0.25):
    // [[0, 0, 0.5, 0.5], [0, 1, 0, -1], [1, 0, 0, 0.25]] locally; then a.
    let ab = [
        [0.0, 0.0, 0.5, 1.5],
        [-3.0, 0.0, 0.0, 1.25],
        [0.0, 2.0, 0.0, 1.0],
    ];
    assert!(close(m.to_root(2), ab), "{:?}", m.to_root(2));
    let b = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, -2.0],
    ];
    assert!(close(m.to_root(3), b), "{:?}", m.to_root(3));
    // Not an object: the identity, and no panic.
    assert!(close(m.to_root(99), identity));
}

/// A part's configuration names model objects by name or path; this finds
/// the one Unity would.
#[test]
fn find_reaches_what_unity_would() {
    let m = hierarchy();
    // Two objects are named "b": a/b (2) comes first in file order.
    assert_eq!(m.find(0, "b"), Some(2));
    assert_eq!(m.find(0, "root"), Some(0));
    assert_eq!(m.find(3, "b"), Some(3));
    assert_eq!(m.find(1, "b"), Some(2));
    assert_eq!(m.find(0, "a/b"), Some(2));
    assert_eq!(m.find(1, "b/missing"), None);
    assert_eq!(m.find(0, "a/missing"), None);
    // A path goes child by child: b is not a child of the root under a.
    assert_eq!(m.find(0, "b/b"), None);
    assert_eq!(m.find(0, "missing"), None);
    assert_eq!(m.find(99, "b"), None);
}

/// Bytes after `PartReader`'s layout.
#[derive(Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn i32(&mut self, v: i32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn f32s(&mut self, vs: &[f32]) -> &mut Self {
        for v in vs {
            self.0.extend_from_slice(&v.to_le_bytes());
        }
        self
    }
    fn bool(&mut self, v: bool) -> &mut Self {
        self.0.push(v as u8);
        self
    }
    fn str(&mut self, s: &str) -> &mut Self {
        assert!(s.len() < 128);
        self.0.push(s.len() as u8);
        self.0.extend_from_slice(s.as_bytes());
        self
    }
    fn header(&mut self, version: i32) -> &mut Self {
        self.i32(76543).i32(version).str("test")
    }
    /// An object's name and an identity transform.
    fn object(&mut self, name: &str) -> &mut Self {
        self.str(name)
            .f32s(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0])
    }
}

/// Review Focus 4: a file from disk that is cut short, damaged or built to
/// exhaust the reader is an error, never a panic or an allocation the file
/// cannot back.
#[test]
fn corrupt_files_are_errors_not_panics() {
    let full = hierarchy();

    // Every truncation. Stock writes no end for the root object and stops
    // at the end of the file wherever the root's next entry would start,
    // so a cut there is a whole (smaller) file to KSP, and to this: the
    // root before its first child, after each of its two children, after
    // the materials and after the textures. Every other cut is an error.
    let mut whole = 0;
    for k in 0..HIERARCHY.len() {
        if let Ok(m) = read(&HIERARCHY[..k]) {
            whole += 1;
            let n = m.objects.len();
            assert!([1, 3, 4].contains(&n), "a cut at {k} read {n} objects");
            assert_eq!(m.objects[1..], full.objects[1..n], "a cut at {k}");
            let root = &m.objects[0];
            assert_eq!(
                root.children,
                full.objects[0].children[..root.children.len()],
                "a cut at {k}"
            );
        }
    }
    assert_eq!(whole, 5);

    // Every byte set to 0xFF in turn: Ok or Err, never a panic.
    for k in 0..HIERARCHY.len() {
        let mut bytes = HIERARCHY.to_vec();
        bytes[k] = 0xFF;
        let _ = read(&bytes);
    }

    // A vertex count of 2^31 (and of 2^31 - 1) in a 100-byte file.
    for count in [i32::MIN, i32::MAX] {
        let mut b = Bytes::default();
        b.header(4)
            .object("root")
            .i32(7)
            .i32(13)
            .i32(count)
            .i32(1)
            .i32(14);
        b.0.resize(100, 0);
        let e = read(&b.0).expect_err("a vertex count past the file");
        assert!(e.message.contains("vertices"), "{e}");
    }

    // Objects nested 100,000 deep.
    let mut b = Bytes::default();
    b.header(4);
    for _ in 0..100_000 {
        b.object("n").i32(0);
    }
    let e = read(&b.0).expect_err("objects nested 100,000 deep");
    assert!(e.message.contains(&MAX_DEPTH.to_string()), "{e}");
    // As deep as allowed reads.
    let mut b = Bytes::default();
    b.header(4).object("n");
    for _ in 1..MAX_DEPTH {
        b.i32(0).object("n");
    }
    for _ in 1..MAX_DEPTH {
        b.i32(1);
    }
    assert_eq!(
        read(&b.0).expect("nested as deep as allowed").objects.len(),
        MAX_DEPTH
    );

    // The wrong magic.
    let mut bytes = HIERARCHY.to_vec();
    bytes[0] ^= 1;
    assert!(read(&bytes).is_err());
    assert!(read(&[]).is_err());

    // A triangle index past the vertices names its object.
    let mut b = Bytes::default();
    b.header(4).object("bad").i32(7).i32(13).i32(3).i32(1);
    b.i32(14)
        .f32s(&[0.0; 9])
        .i32(19)
        .i32(3)
        .i32(0)
        .i32(1)
        .i32(3)
        .i32(22)
        .i32(1);
    let e = read(&b.0).expect_err("an index past the vertices");
    assert!(e.message.contains("'bad'"), "{e}");
    // An unknown entry type, in a version that has no stray words.
    let mut b = Bytes::default();
    b.header(4).object("root").i32(11).i32(1);
    assert!(read(&b.0).is_err());
}

/// Version 0 to 2 files of stock have a stray word after some objects'
/// transforms, which stock reads past as an unknown entry type.
#[test]
fn a_stray_word_after_an_old_transform_is_read_past() {
    for version in [0, 1, 2] {
        let mut b = Bytes::default();
        b.header(version)
            .object("root")
            .f32s(&[1.0])
            .i32(0)
            .object("child")
            .f32s(&[-1.0])
            .i32(1);
        let m = read(&b.0).expect("a stray word after a transform");
        assert_eq!(m.objects.len(), 2);
    }
    let mut b = Bytes::default();
    b.header(3).object("root").f32s(&[1.0]);
    assert!(read(&b.0).is_err(), "version 3 has no stray words");
    let mut b = Bytes::default();
    b.header(2)
        .object("root")
        .i32(24)
        .str("Untagged")
        .i32(0)
        .f32s(&[1.0]);
    assert!(read(&b.0).is_err(), "only directly after the transform");
}

/// Nova's writer writes no `SkinnedMeshRenderer`: one, with one triangle,
/// built here after `PartReader.ReadSkinnedMeshRenderer`.
#[test]
fn a_skinned_renderer_is_read() {
    let mut b = Bytes::default();
    b.header(4).object("root").i32(9);
    // materials, local bounds, quality, update when offscreen, bones.
    b.i32(1)
        .i32(0)
        .f32s(&[0.0; 6])
        .i32(0)
        .bool(false)
        .i32(2)
        .str("root")
        .str("bone");
    // The mesh: vertices, bone weights, bind poses, one triangle.
    b.i32(13).i32(3).i32(1);
    b.i32(14)
        .f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    b.i32(20);
    for _ in 0..3 {
        b.i32(0)
            .f32s(&[1.0])
            .i32(0)
            .f32s(&[0.0])
            .i32(0)
            .f32s(&[0.0])
            .i32(0)
            .f32s(&[0.0]);
    }
    b.i32(21).i32(2).f32s(&[0.0; 32]);
    b.i32(19).i32(3).i32(0).i32(1).i32(2);
    b.i32(22);
    let m = read(&b.0).expect("a skinned renderer");
    let skinned = m.objects[0].skinned.as_ref().expect("the skinned renderer");
    assert_eq!(skinned.bones, ["root", "bone"]);
    assert_eq!(
        skinned.mesh,
        Mesh {
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            triangles: vec![[0, 1, 2]]
        }
    );
    assert!(m.objects[0].mesh.is_none() && !m.objects[0].renderer);
}
