//! KSP's `.mu` model files, read the way stock KSP 1.12.5 reads them
//! (`PartReader.Read` and the functions it calls), keeping what the server
//! needs of a part's model: the object tree with each object's local
//! transform, its meshes (`MeshFilter`, `SkinnedMeshRenderer`) and its
//! colliders.
//!
//! The format, as `PartReader` defines it (all numbers little-endian;
//! strings are .NET `BinaryReader` strings, a 7-bit length then UTF-8):
//!
//! - A header: `int32 76543`, `int32` file version (0 to 5 occur in stock),
//!   a string (the model's name, unused).
//! - The root object: a name, a local position (3 floats), rotation
//!   (x, y, z, w) and scale (3 floats), then entries, each an `int32` type
//!   followed by its data, until `ChildTransformEnd`. `ChildTransformStart`
//!   opens a child object, read the same way, so children are nested in the
//!   stream at the point they appear, in sibling order. Stock's files end
//!   the root with the end of the file instead (no stock file has the root's
//!   `ChildTransformEnd`; Nova's writer writes it); stock reads either.
//! - Entries carry no lengths: every entry type `PartReader` knows is
//!   parsed here, including those not kept (materials in each version's
//!   form, textures, animations, lights, cameras, particle emitters, wheel
//!   colliders). An entry type it does not know is an error, but for one
//!   case stock's files need: in versions 0 to 2 a stray word (a float)
//!   follows some objects' transforms, which stock reads as an entry type it
//!   does not know and passes over.
//!
//! Where this is stricter than stock: stock stops quietly at the end of the
//! file wherever it is, ignores every entry type it does not know, and
//! gives up on a file part-way when Unity refuses something (a second
//! renderer on an object, a triangle index past the vertices). Each of
//! those is an error here (but for the root's end and the stray word
//! above), and so is every count that is larger than the bytes left, and
//! anything after the root's end: nothing is allocated before its count is
//! checked, objects nest at most [`MAX_DEPTH`] deep, and no input makes
//! this panic.

use std::fmt;

/// How deep objects may nest, the root being depth 1.
pub const MAX_DEPTH: usize = 256;

/// The `int32` every model file starts with (`FileType.ModelBinary`).
pub const MAGIC: i32 = 76543;

/// A model file: its objects, the root first, each parent before its
/// children, in file order (a depth-first walk in sibling order).
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub version: i32,
    pub objects: Vec<Object>,
}

/// One object (a `GameObject` and its `Transform`) and the components kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub name: String,
    pub parent: Option<u32>,
    /// File order: KSP's sibling order.
    pub children: Vec<u32>,
    /// Local position, rotation (x, y, z, w as Unity's `Quaternion`) and
    /// scale, relative to the parent.
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    /// `TagAndLayer`; `""` and 0 without one.
    pub tag: String,
    pub layer: i32,
    /// `MeshFilter`.
    pub mesh: Option<Mesh>,
    /// A `MeshRenderer` is on the object.
    pub renderer: bool,
    /// `SkinnedMeshRenderer`.
    pub skinned: Option<Skinned>,
    /// File order.
    pub colliders: Vec<Collider>,
}

/// A triangle mesh in its object's space: every submesh's triangles, in
/// order. Every index is less than `vertices.len()`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

/// A `SkinnedMeshRenderer`: its mesh and the names of its bones.
#[derive(Clone, Debug, PartialEq)]
pub struct Skinned {
    pub mesh: Mesh,
    pub bones: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Collider {
    pub trigger: bool,
    pub shape: ColliderShape,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ColliderShape {
    /// `MeshCollider` and `MeshCollider2` (KSP makes every one convex).
    Mesh(Mesh),
    Box {
        center: [f32; 3],
        size: [f32; 3],
    },
    Sphere {
        center: [f32; 3],
        radius: f32,
    },
    /// `direction` is the axis: 0 x, 1 y, 2 z.
    Capsule {
        center: [f32; 3],
        radius: f32,
        height: f32,
        direction: i32,
    },
    /// A `WheelCollider`: read and kept as a marker; never a shape.
    Wheel,
}

/// Why a file could not be read, and the byte offset where that was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MuError {
    pub offset: usize,
    pub message: String,
}

impl fmt::Display for MuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at byte {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for MuError {}

/// `PartToolsLib.EntryType`.
mod entry {
    pub const CHILD_TRANSFORM_START: i32 = 0;
    pub const CHILD_TRANSFORM_END: i32 = 1;
    pub const ANIMATION: i32 = 2;
    pub const MESH_COLLIDER: i32 = 3;
    pub const SPHERE_COLLIDER: i32 = 4;
    pub const CAPSULE_COLLIDER: i32 = 5;
    pub const BOX_COLLIDER: i32 = 6;
    pub const MESH_FILTER: i32 = 7;
    pub const MESH_RENDERER: i32 = 8;
    pub const SKINNED_MESH_RENDERER: i32 = 9;
    pub const MATERIALS: i32 = 10;
    pub const TEXTURES: i32 = 12;
    pub const MESH_START: i32 = 13;
    pub const MESH_VERTS: i32 = 14;
    pub const MESH_UV: i32 = 15;
    pub const MESH_UV2: i32 = 16;
    pub const MESH_NORMALS: i32 = 17;
    pub const MESH_TANGENTS: i32 = 18;
    pub const MESH_TRIANGLES: i32 = 19;
    pub const MESH_BONE_WEIGHTS: i32 = 20;
    pub const MESH_BIND_POSES: i32 = 21;
    pub const MESH_END: i32 = 22;
    pub const LIGHT: i32 = 23;
    pub const TAG_AND_LAYER: i32 = 24;
    pub const MESH_COLLIDER2: i32 = 25;
    pub const SPHERE_COLLIDER2: i32 = 26;
    pub const CAPSULE_COLLIDER2: i32 = 27;
    pub const BOX_COLLIDER2: i32 = 28;
    pub const WHEEL_COLLIDER: i32 = 29;
    pub const CAMERA: i32 = 30;
    pub const PARTICLE_EMITTER: i32 = 31;
    pub const MESH_VERTEX_COLORS: i32 = 32;
}

/// Read a model file.
pub fn read(bytes: &[u8]) -> Result<Model, MuError> {
    let mut r = Reader {
        bytes,
        pos: 0,
        version: 0,
        texture_slots: 0,
        objects: Vec::new(),
    };
    let magic = r.i32()?;
    if magic != MAGIC {
        return Err(r.error_at(
            0,
            format!("not a model file: it starts with {magic}, not {MAGIC}"),
        ));
    }
    r.version = r.i32()?;
    r.string()?;
    r.objects()?;
    if r.left() > 0 {
        return Err(r.error(format!("{} bytes after the root object's end", r.left())));
    }
    Ok(Model {
        version: r.version,
        objects: r.objects,
    })
}

impl Model {
    /// The object at `path`, child indices from the root (empty: the root).
    pub fn object(&self, path: &[u32]) -> Option<(u32, &Object)> {
        let mut index = 0u32;
        let mut object = self.objects.first()?;
        for &child in path {
            index = *object.children.get(child as usize)?;
            object = self.objects.get(index as usize)?;
        }
        Some((index, object))
    }

    /// The path of object `index` (inverse of [`Model::object`]); empty for
    /// the root or an index that is not an object.
    pub fn path(&self, index: u32) -> Vec<u32> {
        let mut path = Vec::new();
        let mut at = index;
        while let Some(parent) = self.objects.get(at as usize).and_then(|o| o.parent) {
            let Some(place) = self.objects[parent as usize]
                .children
                .iter()
                .position(|&c| c == at)
            else {
                break;
            };
            path.push(place as u32);
            at = parent;
        }
        path.reverse();
        path
    }

    /// The 3×4 affine map from object `index`'s space to the root object's
    /// space, the root's own transform left out (KSP replaces it when it
    /// places the model, `PartLoader.CompileModel`). f64, rows of
    /// `[R·S | t]`. The identity for the root or an index that is not an
    /// object.
    pub fn to_root(&self, index: u32) -> [[f64; 4]; 3] {
        let mut m = IDENTITY;
        let mut at = index;
        while let Some(object) = self.objects.get(at as usize) {
            let Some(parent) = object.parent else { break };
            m = compose(&local(object), &m);
            at = parent;
        }
        m
    }

    /// The first object named `name` in a depth-first walk in file order
    /// from `from`, `from` included (what `Transform.Find` and
    /// `PartVariant.FindChild` reach for a plain name); for a `/`-separated
    /// path, child by child from `from`, each step the first child of that
    /// name.
    pub fn find(&self, from: u32, path: &str) -> Option<u32> {
        self.objects.get(from as usize)?;
        if !path.contains('/') {
            let mut stack = vec![from];
            while let Some(at) = stack.pop() {
                let object = &self.objects[at as usize];
                if object.name == path {
                    return Some(at);
                }
                stack.extend(object.children.iter().rev());
            }
            return None;
        }
        let mut at = from;
        for step in path.split('/') {
            at = *self.objects[at as usize]
                .children
                .iter()
                .find(|&&c| self.objects[c as usize].name == step)?;
        }
        Some(at)
    }
}

const IDENTITY: [[f64; 4]; 3] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

/// An object's local transform, `[R·S | t]`, as Unity builds it: the
/// rotation of the quaternion normalised (a zero quaternion is no rotation).
fn local(o: &Object) -> [[f64; 4]; 3] {
    let [x, y, z, w] = o.rotation.map(f64::from);
    let n = x * x + y * y + z * z + w * w;
    let s = if n > 0.0 { 2.0 / n } else { 0.0 };
    let r = [
        [
            1.0 - s * (y * y + z * z),
            s * (x * y - z * w),
            s * (x * z + y * w),
        ],
        [
            s * (x * y + z * w),
            1.0 - s * (x * x + z * z),
            s * (y * z - x * w),
        ],
        [
            s * (x * z - y * w),
            s * (y * z + x * w),
            1.0 - s * (x * x + y * y),
        ],
    ];
    let scale = o.scale.map(f64::from);
    let t = o.position.map(f64::from);
    let mut m = [[0.0; 4]; 3];
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = r[i][j] * scale[j];
        }
        m[i][3] = t[i];
    }
    m
}

/// `a · b` for affine maps.
fn compose(a: &[[f64; 4]; 3], b: &[[f64; 4]; 3]) -> [[f64; 4]; 3] {
    let mut m = [[0.0; 4]; 3];
    for i in 0..3 {
        for j in 0..4 {
            m[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum::<f64>();
        }
        m[i][3] += a[i][3];
    }
    m
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    version: i32,
    /// `PartReader.textureDummies.Count`: one past the highest texture
    /// index a material has named so far.
    texture_slots: i64,
    objects: Vec<Object>,
}

impl Reader<'_> {
    fn error_at(&self, offset: usize, message: String) -> MuError {
        MuError { offset, message }
    }

    fn error(&self, message: String) -> MuError {
        self.error_at(self.pos, message)
    }

    fn left(&self) -> usize {
        self.bytes.len() - self.pos
    }

    fn take(&mut self, n: usize) -> Result<&[u8], MuError> {
        if n > self.left() {
            return Err(self.error(format!("the file ends {} bytes short", n - self.left())));
        }
        let at = self.pos;
        self.pos += n;
        Ok(&self.bytes[at..at + n])
    }

    fn skip(&mut self, n: usize) -> Result<(), MuError> {
        self.take(n).map(|_| ())
    }

    fn i32(&mut self) -> Result<i32, MuError> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32(&mut self) -> Result<f32, MuError> {
        let b = self.take(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// .NET's `ReadBoolean`: any byte but 0 is true.
    fn bool(&mut self) -> Result<bool, MuError> {
        Ok(self.take(1)?[0] != 0)
    }

    fn vec3(&mut self) -> Result<[f32; 3], MuError> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    fn vec4(&mut self) -> Result<[f32; 4], MuError> {
        Ok([self.f32()?, self.f32()?, self.f32()?, self.f32()?])
    }

    /// .NET's `ReadString`: a 7-bit encoded length, then UTF-8 (invalid
    /// sequences replaced, as .NET's decoder does).
    fn string(&mut self) -> Result<String, MuError> {
        let at = self.pos;
        let mut len: u32 = 0;
        for shift in (0..35).step_by(7) {
            let b = self.take(1)?[0];
            len |= u32::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                if len > i32::MAX as u32 {
                    break;
                }
                let text = self.take(len as usize)?;
                return Ok(String::from_utf8_lossy(text).into_owned());
            }
        }
        Err(self.error_at(at, "a string's length is malformed".into()))
    }

    /// A count read from the file, checked against the bytes left: `count`
    /// items of at least `size` bytes each must fit.
    fn count(&mut self, size: usize, what: &str) -> Result<usize, MuError> {
        let at = self.pos;
        let n = self.i32()?;
        self.check(at, n, size, what)
    }

    fn check(&self, at: usize, n: i32, size: usize, what: &str) -> Result<usize, MuError> {
        if n < 0 {
            return Err(self.error_at(at, format!("{n} {what}")));
        }
        let n = n as usize;
        if n.saturating_mul(size) > self.left() {
            return Err(self.error_at(
                at,
                format!("{n} {what}, more than the {} bytes left hold", self.left()),
            ));
        }
        Ok(n)
    }

    /// `PartReader.ReadChild`, for the root and every object under it.
    /// Iterative, so that nesting costs no stack.
    fn objects(&mut self) -> Result<(), MuError> {
        // The open objects, innermost last: index and where its entries begin.
        let mut open = vec![self.begin_object(None)?];
        while let Some(&(index, body)) = open.last() {
            if self.left() == 0 {
                // Stock writes no end for the root: the file ends it.
                if open.len() == 1 {
                    return Ok(());
                }
                let name = &self.objects[index as usize].name;
                return Err(self.error(format!("the file ends inside object '{name}'")));
            }
            let at = self.pos;
            let kind = self.i32()?;
            match kind {
                entry::CHILD_TRANSFORM_START => {
                    if open.len() >= MAX_DEPTH {
                        return Err(
                            self.error_at(at, format!("objects nest more than {MAX_DEPTH} deep"))
                        );
                    }
                    open.push(self.begin_object(Some(index))?);
                }
                entry::CHILD_TRANSFORM_END => {
                    open.pop();
                }
                _ => self.entry(index, body, kind, at)?,
            }
        }
        Ok(())
    }

    /// An object's name and transform: the object, and where its entries
    /// begin.
    fn begin_object(&mut self, parent: Option<u32>) -> Result<(u32, usize), MuError> {
        let index = self.objects.len() as u32;
        let name = self.string()?;
        let position = self.vec3()?;
        let rotation = self.vec4()?;
        let scale = self.vec3()?;
        if let Some(p) = parent {
            self.objects[p as usize].children.push(index);
        }
        self.objects.push(Object {
            name,
            parent,
            children: Vec::new(),
            position,
            rotation,
            scale,
            tag: String::new(),
            layer: 0,
            mesh: None,
            renderer: false,
            skinned: None,
            colliders: Vec::new(),
        });
        Ok((index, self.pos))
    }

    /// One entry of object `index` other than a child's start or end:
    /// `kind` read at `at`; the object's entries begin at `body`.
    fn entry(&mut self, index: u32, body: usize, kind: i32, at: usize) -> Result<(), MuError> {
        match kind {
            entry::MESH_FILTER => {
                let mesh = self.mesh(index)?;
                let o = &mut self.objects[index as usize];
                if o.mesh.is_some() {
                    return Err(MuError {
                        offset: at,
                        message: format!("object '{}' has a second MeshFilter", o.name),
                    });
                }
                o.mesh = Some(mesh);
            }
            entry::MESH_RENDERER => {
                self.renderer_once(index, at)?;
                self.mesh_renderer()?;
                self.objects[index as usize].renderer = true;
            }
            entry::SKINNED_MESH_RENDERER => {
                self.renderer_once(index, at)?;
                let skinned = self.skinned_mesh_renderer(index)?;
                self.objects[index as usize].skinned = Some(skinned);
            }
            entry::ANIMATION => self.animation()?,
            entry::MESH_COLLIDER => {
                let _convex = self.bool()?;
                let mesh = self.mesh(index)?;
                self.collider(index, false, ColliderShape::Mesh(mesh));
            }
            entry::MESH_COLLIDER2 => {
                let trigger = self.bool()?;
                let _convex = self.bool()?;
                let mesh = self.mesh(index)?;
                self.collider(index, trigger, ColliderShape::Mesh(mesh));
            }
            entry::BOX_COLLIDER | entry::BOX_COLLIDER2 => {
                let trigger = kind == entry::BOX_COLLIDER2 && self.bool()?;
                let size = self.vec3()?;
                let center = self.vec3()?;
                self.collider(index, trigger, ColliderShape::Box { center, size });
            }
            entry::SPHERE_COLLIDER | entry::SPHERE_COLLIDER2 => {
                let trigger = kind == entry::SPHERE_COLLIDER2 && self.bool()?;
                let radius = self.f32()?;
                let center = self.vec3()?;
                self.collider(index, trigger, ColliderShape::Sphere { center, radius });
            }
            entry::CAPSULE_COLLIDER => {
                let radius = self.f32()?;
                let direction = self.i32()?;
                let center = self.vec3()?;
                // The old entry has no height: the collider keeps the
                // one Unity gives a new CapsuleCollider.
                let height = UNITY_CAPSULE_HEIGHT;
                self.collider(
                    index,
                    false,
                    ColliderShape::Capsule {
                        center,
                        radius,
                        height,
                        direction,
                    },
                );
            }
            entry::CAPSULE_COLLIDER2 => {
                let trigger = self.bool()?;
                let radius = self.f32()?;
                let height = self.f32()?;
                let direction = self.i32()?;
                let center = self.vec3()?;
                self.collider(
                    index,
                    trigger,
                    ColliderShape::Capsule {
                        center,
                        radius,
                        height,
                        direction,
                    },
                );
            }
            entry::WHEEL_COLLIDER => {
                // mass, radius, suspension distance, centre (3), the
                // suspension spring (3), two friction curves (5 each).
                self.skip(19 * 4)?;
                self.collider(index, false, ColliderShape::Wheel);
            }
            entry::MATERIALS => self.materials()?,
            entry::TEXTURES => self.textures()?,
            entry::LIGHT => {
                // type, intensity, range, colour, culling mask; the spot
                // angle from version 2.
                self.skip(4 + 4 + 4 + 16 + 4)?;
                if self.version > 1 {
                    self.skip(4)?;
                }
            }
            entry::TAG_AND_LAYER => {
                let tag = self.string()?;
                let layer = self.i32()?;
                let o = &mut self.objects[index as usize];
                o.tag = tag;
                o.layer = layer;
            }
            entry::CAMERA => {
                // clear flags, background colour, culling mask,
                // orthographic, field of view, near, far, depth.
                self.skip(4 + 16 + 4 + 1 + 4 * 4)?;
            }
            entry::PARTICLE_EMITTER => self.particle_emitter()?,
            // Files of versions 0 to 2 have a stray word after some
            // objects' transforms (a float: 1.0 most often). Stock
            // reads it as an entry type it does not know and goes on;
            // so does this, there and nowhere else.
            _ if at == body && self.version <= 2 => {}
            _ => {
                let name = &self.objects[index as usize].name;
                return Err(
                    self.error_at(at, format!("unknown entry type {kind} in object '{name}'"))
                );
            }
        }
        Ok(())
    }

    fn renderer_once(&self, index: u32, at: usize) -> Result<(), MuError> {
        let o = &self.objects[index as usize];
        if o.renderer || o.skinned.is_some() {
            return Err(self.error_at(at, format!("object '{}' has a second renderer", o.name)));
        }
        Ok(())
    }

    fn collider(&mut self, index: u32, trigger: bool, shape: ColliderShape) {
        self.objects[index as usize]
            .colliders
            .push(Collider { trigger, shape });
    }

    /// `ReadMeshRenderer`: shadow flags from version 1, material indices.
    fn mesh_renderer(&mut self) -> Result<(), MuError> {
        if self.version >= 1 {
            self.skip(2)?;
        }
        let n = self.count(4, "materials on a MeshRenderer")?;
        self.skip(n * 4)
    }

    /// `ReadSkinnedMeshRenderer`.
    fn skinned_mesh_renderer(&mut self, index: u32) -> Result<Skinned, MuError> {
        let n = self.count(4, "materials on a SkinnedMeshRenderer")?;
        self.skip(n * 4)?;
        // local bounds (centre, size), quality, update when offscreen.
        self.skip(24 + 4 + 1)?;
        let n = self.count(1, "bones")?;
        let mut bones = Vec::with_capacity(n);
        for _ in 0..n {
            bones.push(self.string()?);
        }
        let mesh = self.mesh(index)?;
        Ok(Skinned { mesh, bones })
    }

    /// `ReadMesh`, for object `index` (named in errors).
    fn mesh(&mut self, index: u32) -> Result<Mesh, MuError> {
        let at = self.pos;
        let start = self.i32()?;
        if start != entry::MESH_START {
            let name = &self.objects[index as usize].name;
            return Err(self.error_at(
                at,
                format!("object '{name}': a mesh starts with {start}, not MeshStart"),
            ));
        }
        let count_at = self.pos;
        let n = self.i32()?;
        let _submeshes = self.i32()?;
        let per_vertex = |r: &Self, size: usize| r.check(count_at, n, size, "vertices");
        let mut mesh = Mesh::default();
        loop {
            let at = self.pos;
            match self.i32()? {
                entry::MESH_END => break,
                entry::MESH_VERTS => {
                    let n = per_vertex(self, 12)?;
                    let mut vertices = Vec::with_capacity(n);
                    for _ in 0..n {
                        vertices.push(self.vec3()?);
                    }
                    mesh.vertices = vertices;
                }
                entry::MESH_UV | entry::MESH_UV2 => {
                    let n = per_vertex(self, 8)?;
                    self.skip(n * 8)?;
                }
                entry::MESH_NORMALS => {
                    let n = per_vertex(self, 12)?;
                    self.skip(n * 12)?;
                }
                entry::MESH_TANGENTS => {
                    let n = per_vertex(self, 16)?;
                    self.skip(n * 16)?;
                }
                entry::MESH_BONE_WEIGHTS => {
                    let n = per_vertex(self, 32)?;
                    self.skip(n * 32)?;
                }
                entry::MESH_VERTEX_COLORS => {
                    let n = per_vertex(self, 4)?;
                    self.skip(n * 4)?;
                }
                entry::MESH_BIND_POSES => {
                    let n = self.count(64, "bind poses")?;
                    self.skip(n * 64)?;
                }
                entry::MESH_TRIANGLES => {
                    let n = self.count(4, "triangle indices")?;
                    if n % 3 != 0 {
                        let name = &self.objects[index as usize].name;
                        return Err(self.error_at(
                            at,
                            format!("object '{name}': {n} triangle indices, not a multiple of 3"),
                        ));
                    }
                    mesh.triangles.reserve(n / 3);
                    for _ in 0..n / 3 {
                        let t = [self.i32()?, self.i32()?, self.i32()?];
                        // Checked against the vertices at the end: stock's
                        // `SetTriangles` checks against those set so far.
                        mesh.triangles
                            .push(t.map(|i| if i < 0 { u32::MAX } else { i as u32 }));
                    }
                }
                other => {
                    let name = &self.objects[index as usize].name;
                    return Err(self.error_at(
                        at,
                        format!("object '{name}': unknown mesh entry type {other}"),
                    ));
                }
            }
        }
        let vertices = mesh.vertices.len();
        if let Some(bad) = mesh
            .triangles
            .iter()
            .flatten()
            .find(|&&i| i as usize >= vertices)
        {
            let name = &self.objects[index as usize].name;
            let bad = if *bad == u32::MAX {
                "a negative index".to_string()
            } else {
                format!("index {bad}")
            };
            return Err(self.error_at(
                at,
                format!("object '{name}': a triangle has {bad}, past its {vertices} vertices"),
            ));
        }
        Ok(mesh)
    }

    /// The `Materials` entry: each material in its version's form.
    fn materials(&mut self) -> Result<(), MuError> {
        let n = self.count(1, "materials")?;
        for _ in 0..n {
            if self.version >= 4 {
                self.material4()?;
            } else {
                self.material()?;
            }
        }
        Ok(())
    }

    /// `ReadMaterial`: a name and a `ShaderType`, whose properties follow in
    /// a fixed order per type.
    fn material(&mut self) -> Result<(), MuError> {
        self.string()?;
        // T a texture, C a colour, F a float.
        let properties: &[u8] = match self.i32()? {
            2 => b"TCF",       // Specular
            3 => b"TT",        // Bumped
            4 => b"TTCF",      // BumpedSpecular
            5 => b"TTC",       // Emissive
            6 => b"TCFTC",     // EmissiveSpecular
            7 => b"TTCFTC",    // EmissiveBumpedSpecular
            8 => b"TF",        // AlphaCutout
            9 => b"TTF",       // AlphaCutoutBumped
            10 => b"T",        // Alpha
            11 => b"TFCF",     // AlphaSpecular
            12 | 13 => b"TC",  // AlphaUnlit, Unlit
            14 | 15 => b"TCF", // ParticleAlpha, ParticleAdditive
            16 => b"TTTFF",    // BumpedSpecularMap
            _ => b"T",         // Diffuse, and stock's default for any other
        };
        for p in properties {
            match p {
                b'T' => self.material_texture()?,
                b'C' => self.skip(16)?,
                _ => self.skip(4)?,
            }
        }
        Ok(())
    }

    /// `ReadMaterial4`: a name, a shader name and typed properties.
    fn material4(&mut self) -> Result<(), MuError> {
        self.string()?;
        self.string()?;
        let n = self.count(5, "material properties")?;
        for _ in 0..n {
            self.string()?;
            let at = self.pos;
            match self.i32()? {
                0 | 1 => self.skip(16)?, // Color, Vector
                2 | 3 => self.skip(4)?,  // Float, Range
                4 => self.material_texture()?,
                other => {
                    return Err(self.error_at(at, format!("unknown shader property type {other}")))
                }
            }
        }
        Ok(())
    }

    /// `ReadMaterialTexture`: a texture index (-1 for none), its scale and
    /// offset.
    fn material_texture(&mut self) -> Result<(), MuError> {
        let at = self.pos;
        let texture = self.i32()?;
        if texture < -1 {
            return Err(self.error_at(at, format!("texture index {texture}")));
        }
        self.texture_slots = self.texture_slots.max(i64::from(texture) + 1);
        self.skip(16)
    }

    /// `ReadTextures`: as stock, the list is read only when it is as long
    /// as the materials' texture indices make it; otherwise stock reads
    /// nothing more of it, and neither does this.
    fn textures(&mut self) -> Result<(), MuError> {
        let n = self.i32()?;
        if i64::from(n) != self.texture_slots {
            return Ok(());
        }
        for _ in 0..n {
            self.string()?;
            self.skip(4)?;
        }
        Ok(())
    }

    /// `ReadAnimation` (the same in every version).
    fn animation(&mut self) -> Result<(), MuError> {
        let clips = self.count(1, "animation clips")?;
        for _ in 0..clips {
            self.string()?;
            // local bounds (centre, size), wrap mode.
            self.skip(24 + 4)?;
            let curves = self.count(1, "animation curves")?;
            for _ in 0..curves {
                self.string()?;
                self.string()?;
                // type, pre- and post-wrap modes.
                self.skip(12)?;
                // time, value, in and out tangents, tangent mode.
                let keys = self.count(20, "keyframes")?;
                self.skip(keys * 20)?;
            }
        }
        self.string()?;
        self.skip(1)
    }

    /// `ReadParticles`: a `KSPParticleEmitter`'s fields, in stock's order.
    fn particle_emitter(&mut self) -> Result<(), MuError> {
        const B: usize = 1;
        const I: usize = 4;
        const F: usize = 4;
        const V3: usize = 12;
        const C: usize = 16;
        let fields = [
            B,      // emit
            I,      // shape
            V3,     // shape3D
            2 * F,  // shape2D
            F,      // shape1D
            C,      // color
            B,      // useWorldSpace
            4 * F,  // minSize, maxSize, minEnergy, maxEnergy
            2 * I,  // minEmission, maxEmission
            3 * V3, // worldVelocity, localVelocity, rndVelocity
            3 * F,  // emitterVelocityScale, angularVelocity, rndAngularVelocity
            2 * B,  // rndRotation, doesAnimateColor
            5 * C,  // colorAnimation
            2 * V3, // worldRotationAxis, localRotationAxis
            F,      // sizeGrow
            2 * V3, // rndForce, force
            F,      // damping
            2 * B,  // castShadows, recieveShadows
            3 * F,  // lengthScale, velocityScale, maxParticleSize
            I,      // particleRenderMode
            3 * I,  // uvAnimationXTile, uvAnimationYTile, uvAnimationCycles
            I,      // material index
        ];
        self.skip(fields.iter().sum())
    }
}

/// The height Unity gives a `CapsuleCollider` added to an object with no
/// mesh, which the old `CapsuleCollider` entry leaves in place. No stock
/// file has that entry.
const UNITY_CAPSULE_HEIGHT: f32 = 1.0;
