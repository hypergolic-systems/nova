//! Part meshes: the triangles a part's shape is made of, from KSP's own
//! `.mu` model files (plan Decisions 2, 19, 20).
//!
//! A part's shape is a list of [`Placement`]s, each one mesh of a model
//! file (or triangles given as they are) and where it sits in the part.
//! Which meshes make a part, and where, is KSP's to say: it reports them
//! once per install (a later task). With no KSP the server works the same
//! list out of the part's `PART` config, as KSP's part loader builds the
//! model ([`assemble_from_config`]). Either way the triangles come from the
//! files through a [`MeshLibrary`], and [`choose`] takes FAR's choice of
//! colliders or renderers.
//!
//! Files are read here and nowhere else, at startup
//! ([`crate::catalog::Catalog::from_dirs`]) and at the edge of the network
//! ([`resolve_report`], from `net.rs`, before the core sees KSP's report);
//! the core only ever holds triangles.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use nova_aero::geometry::{box_mesh, capsule_mesh, sphere_mesh, Affine, PartShape, Pose, V3, MAX_TRIANGLES_PER_PART};
use nova_proto::control as cp;

/// The most placements one part may have in one state (Decision 19).
pub const MAX_MESHES_PER_PART: usize = 256;

/// The largest model file read, bytes: stock's largest is a few megabytes.
pub const MAX_MODEL_BYTES: u64 = 64 << 20;

/// The most failed reads a [`MeshLibrary`] remembers. A URL in a peer's
/// report is the peer's to choose, so the failures are capped: past the
/// cap a failure is not remembered (it is read again if named again).
pub const MAX_CACHED_FAILURES: usize = 1024;

/// The most triangles [`resolve_report`] reads from files for one report
/// (one message holds several copies of them for a moment); placements
/// beyond it stay file references, which the core asks KSP for.
pub const MAX_TRIANGLES_PER_REPORT: usize = 2_097_152;

/// The most file placements [`resolve_report`] looks at in one report; the
/// rest stay file references.
pub const MAX_PLACEMENTS_PER_REPORT: usize = 16_384;

/// The deepest object path a placement may give (`ksp_mu::MAX_DEPTH`).
const MAX_PATH: usize = ksp_mu::MAX_DEPTH;

/// Unity's `TransparentFX` layer: meshes on it are not part of the
/// renderers' bounds (FAR, study §1.1.3).
pub const TRANSPARENT_FX_LAYER: i32 = 1;

/// KSP's `PART` default `rescaleFactor` (`PartLoader.ParsePart`, line 1768).
pub const DEFAULT_RESCALE_FACTOR: f64 = 1.25;

/// The state of a part a shape is for (Decision 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShapeKey {
    /// A part that does not change shape, or one at its model's rest pose.
    Fixed,
    /// A deployable part at the start of its deploy animation.
    Folded,
    /// A deployable part at the end of its deploy animation.
    Extended,
}

/// What a mesh is to Unity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MeshKind {
    /// A `MeshFilter`'s mesh with a `MeshRenderer` on the same object.
    Renderer,
    /// A `SkinnedMeshRenderer`'s mesh.
    Skinned,
    MeshCollider,
    BoxCollider,
    SphereCollider,
    CapsuleCollider,
}

impl MeshKind {
    fn is_collider(self) -> bool {
        !matches!(self, MeshKind::Renderer | MeshKind::Skinned)
    }
}

/// Where a mesh's triangles are.
#[derive(Clone, Debug, PartialEq)]
pub enum MeshSource {
    /// In a model file: its GameData URL without `.mu`, the object's path
    /// (child indices from the model's root object, file order), and which
    /// component of the placement's kind on that object (0 for a renderer).
    File { model: String, path: Vec<u32>, component: u32 },
    /// Given as they are, already in the part's axes.
    Triangles(PartShape),
}

/// One mesh of a part and where it sits.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub kind: MeshKind,
    pub source: MeshSource,
    /// From the mesh's own space to the part's axes; the identity for
    /// [`MeshSource::Triangles`].
    pub to_part: Affine,
    /// The object's Unity layer.
    pub layer: i32,
    /// A collider that is a trigger.
    pub trigger: bool,
    /// It slides with a landing leg's strut.
    pub strut: bool,
    /// The object's name, for messages.
    pub object: String,
}

/// A placement's triangles, in the part's axes.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub kind: MeshKind,
    pub layer: i32,
    pub trigger: bool,
    pub strut: bool,
    pub shape: PartShape,
}

/// The model files the server reads triangles from: a GameData directory,
/// or the fixture's models compiled into the server
/// ([`crate::catalog::FIXTURE_MODELS`]). Each file is parsed once.
#[derive(Debug, Default)]
pub struct MeshLibrary {
    gamedata: Option<PathBuf>,
    cache: BTreeMap<String, Result<Arc<ksp_mu::Model>, String>>,
    /// How many of `cache` are failures ([`MAX_CACHED_FAILURES`]).
    failures: usize,
}

/// Whether a URL names a file inside GameData: relative, no `..`, `.`, `\`
/// or NUL, no empty step. Checked on the URL's own words, not by resolving
/// links: an install may hold GameData's directories as symbolic links
/// (the harness's clones do), and KSP follows them.
fn check_url(url: &str) -> Result<(), String> {
    if url.is_empty() {
        return Err("an empty model URL".to_string());
    }
    if url.contains('\\') || url.contains('\0') {
        return Err(format!("the model URL {url:?} holds a backslash or a NUL"));
    }
    if url.split('/').any(|step| step.is_empty() || step == "." || step == "..") {
        return Err(format!("the model URL {url:?} is not a path inside GameData"));
    }
    if !Path::new(url).components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("the model URL {url:?} is not a path inside GameData"));
    }
    Ok(())
}

impl MeshLibrary {
    /// A library on a GameData directory; `None`: the compiled-in fixture
    /// models only.
    pub fn new(gamedata: Option<&Path>) -> MeshLibrary {
        MeshLibrary { gamedata: gamedata.map(Path::to_path_buf), cache: BTreeMap::new(), failures: 0 }
    }

    /// How many failed reads are remembered (at most [`MAX_CACHED_FAILURES`]).
    pub fn cached_failures(&self) -> usize {
        self.failures
    }

    /// The model `<gamedata>/<url>.mu`, parsed once. Refuses a URL that is
    /// empty, absolute, holds `..`, `\` or NUL, or otherwise leaves
    /// GameData, without reading anything.
    pub fn model(&mut self, url: &str) -> Result<Arc<ksp_mu::Model>, String> {
        check_url(url)?;
        if let Some(cached) = self.cache.get(url) {
            return cached.clone();
        }
        let read = self.read(url);
        if read.is_ok() || self.failures < MAX_CACHED_FAILURES {
            self.failures += usize::from(read.is_err());
            self.cache.insert(url.to_string(), read.clone());
        }
        read
    }

    fn read(&self, url: &str) -> Result<Arc<ksp_mu::Model>, String> {
        let file = format!("{url}.mu");
        let bytes = match &self.gamedata {
            None => match crate::catalog::FIXTURE_MODELS.iter().find(|(path, _)| *path == file) {
                Some((_, bytes)) => bytes.to_vec(),
                None => return Err(format!("{file}: no such model in the built-in fixture")),
            },
            Some(dir) => {
                use std::io::Read;
                let path = dir.join(&file);
                let metadata = std::fs::metadata(&path).map_err(|e| format!("{file}: {e}"))?;
                if !metadata.is_file() {
                    return Err(format!("{file}: not a file"));
                }
                // Read no more than the limit allows, whatever the size said.
                let mut bytes = Vec::new();
                std::fs::File::open(&path)
                    .and_then(|f| f.take(MAX_MODEL_BYTES + 1).read_to_end(&mut bytes))
                    .map_err(|e| format!("{file}: {e}"))?;
                if bytes.len() as u64 > MAX_MODEL_BYTES {
                    return Err(format!("{file}: more than the {MAX_MODEL_BYTES} bytes a model may have"));
                }
                bytes
            }
        };
        ksp_mu::read(&bytes).map(Arc::new).map_err(|e| format!("{file}: {e}"))
    }

    /// The models directly in the directory `dir_url` (a GameData URL), as
    /// URLs without `.mu`, in byte order of name. Only a lower-case `.mu`
    /// is a model, as KSP's `GameDatabase` matches extensions exactly
    /// (`UrlDir.UrlFile` takes the extension as it is, `GameDatabase.cs`
    /// line 955 compares it with the loader's `"mu"`). Nothing for a URL that
    /// is not inside GameData or a directory that cannot be read.
    pub fn models_in(&self, dir_url: &str) -> Vec<String> {
        if check_url(dir_url).is_err() {
            return Vec::new();
        }
        let mut found: Vec<String> = match &self.gamedata {
            None => crate::catalog::FIXTURE_MODELS
                .iter()
                .filter_map(|(path, _)| {
                    let (dir, name) = path.rsplit_once('/')?;
                    let stem = name.strip_suffix(".mu")?;
                    (dir == dir_url).then(|| format!("{dir}/{stem}"))
                })
                .collect(),
            Some(root) => {
                let Ok(entries) = std::fs::read_dir(root.join(dir_url)) else { return Vec::new() };
                entries
                    .flatten()
                    .filter(|e| e.path().is_file())
                    .filter_map(|e| {
                        let name = e.file_name().into_string().ok()?;
                        let (stem, ext) = name.rsplit_once('.')?;
                        (ext == "mu").then(|| format!("{dir_url}/{stem}"))
                    })
                    .collect()
            }
        };
        found.sort();
        found
    }

    /// How many triangles the placement has, read from the model without
    /// placing them: what [`Self::resolve`] costs, before paying it.
    pub fn triangle_count(&mut self, p: &Placement) -> Result<usize, String> {
        match &p.source {
            MeshSource::Triangles(shape) => Ok(shape.triangles.len()),
            MeshSource::File { model: url, path, component } => {
                let model = self.model(url)?;
                let Some((_, object)) = model.object(path) else {
                    return Err(format!("{url}.mu has no object at {path:?}"));
                };
                count_of(object, p.kind, *component as usize)
                    .ok_or_else(|| format!("{url}.mu: object {:?} has no {:?} number {component}", object.name, p.kind))
            }
        }
    }

    /// The placement's triangles in the part's axes, with Decision 19's
    /// checks (every vertex finite and within `MAX_COORD_M`, the placement's
    /// matrix sound, at most `MAX_TRIANGLES_PER_PART`); box, sphere and
    /// capsule colliders tessellated. `Err` says what is wrong, naming the
    /// file and object.
    pub fn resolve(&mut self, p: &Placement) -> Result<Resolved, String> {
        let source = match &p.source {
            MeshSource::Triangles(_) => return resolve_given(p),
            MeshSource::File { model: url, path, component } => {
                let model = self.model(url)?;
                let Some((_, object)) = model.object(path) else {
                    return Err(format!("{url}.mu has no object at {path:?}"));
                };
                mesh_of(object, p.kind, *component as usize)
                    .ok_or_else(|| format!("{url}.mu: object {:?} has no {:?} number {component}", object.name, p.kind))?
            }
        };
        place(p, &source)
    }
}

/// A placement's triangles in the part's axes, with [`MeshLibrary::resolve`]'s
/// checks, for a placement that gives them as they are: no file is read, so
/// the core may call it. `Err` for a file reference.
pub fn resolve_given(p: &Placement) -> Result<Resolved, String> {
    match &p.source {
        MeshSource::Triangles(shape) => place(p, shape),
        MeshSource::File { model, .. } => Err(format!("{model}.mu: object {:?} is a file reference", p.object)),
    }
}

fn place(p: &Placement, source: &PartShape) -> Result<Resolved, String> {
    let mut shape = PartShape::default();
    shape.append(source, &p.to_part).map_err(|e| match &p.source {
        MeshSource::File { model, .. } => format!("{model}.mu: object {:?}: {e}", p.object),
        MeshSource::Triangles(_) => format!("object {:?}: {e}", p.object),
    })?;
    // KSP makes every mesh collider convex, and PhysX collides with its
    // hull: a collider that is a wall open at its ends (stock's tanks and
    // the Mk1 pod) is the solid it bounds, not a shell the air floods
    // (AERO-3).
    if p.kind == MeshKind::MeshCollider {
        shape = shape.convex_hull();
    }
    Ok(Resolved { kind: p.kind, layer: p.layer, trigger: p.trigger, strut: p.strut, shape })
}

// ---- KSP's report (proto/nova_control.proto, PartMeshes) --------------------------

/// The state a report names; `None` for one that is not a state.
pub fn shape_key(state: i32) -> Option<ShapeKey> {
    match cp::ShapeState::try_from(state).ok()? {
        cp::ShapeState::Fixed => Some(ShapeKey::Fixed),
        cp::ShapeState::Folded => Some(ShapeKey::Folded),
        cp::ShapeState::Extended => Some(ShapeKey::Extended),
        cp::ShapeState::Unspecified => None,
    }
}

/// The protocol's state for a key.
pub fn shape_state(key: ShapeKey) -> cp::ShapeState {
    match key {
        ShapeKey::Fixed => cp::ShapeState::Fixed,
        ShapeKey::Folded => cp::ShapeState::Folded,
        ShapeKey::Extended => cp::ShapeState::Extended,
    }
}

fn mesh_kind(kind: i32) -> Option<MeshKind> {
    match cp::MeshKind::try_from(kind).ok()? {
        cp::MeshKind::Renderer => Some(MeshKind::Renderer),
        cp::MeshKind::Skinned => Some(MeshKind::Skinned),
        cp::MeshKind::MeshCollider => Some(MeshKind::MeshCollider),
        cp::MeshKind::BoxCollider => Some(MeshKind::BoxCollider),
        cp::MeshKind::SphereCollider => Some(MeshKind::SphereCollider),
        cp::MeshKind::CapsuleCollider => Some(MeshKind::CapsuleCollider),
        cp::MeshKind::Unspecified => None,
    }
}

/// Why a report's meshes for a part were not taken.
#[derive(Clone, Debug, PartialEq)]
pub enum MeshesRefused {
    /// Not sound (a value that is not a number, an index out of range, a
    /// matrix that is not one, too many placements, ...): KSP's whole
    /// report is refused.
    Malformed(String),
    /// Sound, but a placement has more triangles than a part may have:
    /// the part is left with no shape in that state, the rest is taken.
    OverLimit(String),
}

impl std::fmt::Display for MeshesRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MeshesRefused::Malformed(e) | MeshesRefused::OverLimit(e) => f.write_str(e),
        }
    }
}

/// The animation a part's shape is reported at both ends of (its solar
/// panel's or folding radiator's, else its antenna's, else its landing leg's: the order of
/// `world::Part::deploy_ramp`), `None` for a part that does not change
/// shape: it is reported `FIXED` only (Decision 12).
pub fn deploy_animation(def: &crate::catalog::PartDef) -> Option<&str> {
    def.panel_deploy().or(def.antenna_deploy()).or(def.leg.as_ref().map(|l| &l.deploy)).map(|d| d.animation.as_str())
}

/// One placement of a report, checked (Decision 19): a known kind; either
/// triangles (no model, no matrix; whole triples, at most
/// `MAX_TRIANGLES_PER_PART`, every vertex finite within `MAX_COORD_M`, every
/// index in range) or a file reference (a model URL, a path at most
/// `ksp_mu::MAX_DEPTH` deep, a matrix of 12 numbers that is
/// [valid](Affine::is_valid)). The URL itself is not checked here: one that
/// leaves GameData is never read ([`MeshLibrary::model`]) and so is asked
/// of KSP. `Err` says what is wrong; the caller names the part. Empty
/// triangles are a mesh KSP has no triangles for: sound, and nothing.
pub fn placement_from_proto(m: &cp::MeshPlacement) -> Result<Placement, MeshesRefused> {
    use MeshesRefused::Malformed;
    let object = &m.object;
    let kind = mesh_kind(m.kind).ok_or_else(|| Malformed(format!("object {object:?}: mesh kind {} is not one", m.kind)))?;
    let (source, to_part) = match &m.triangles {
        Some(t) => {
            if !m.model.is_empty() || !m.to_part.is_empty() {
                return Err(Malformed(format!("object {object:?}: triangles with a model or a matrix")));
            }
            if t.vertices.len() % 3 != 0 || t.indices.len() % 3 != 0 {
                return Err(Malformed(format!("object {object:?}: vertices or indices that are not whole triples")));
            }
            let triangles = t.indices.len() / 3;
            if triangles > MAX_TRIANGLES_PER_PART {
                return Err(MeshesRefused::OverLimit(format!(
                    "object {object:?}: {triangles} triangles, more than the {MAX_TRIANGLES_PER_PART} a part may have"
                )));
            }
            let vertices = t.vertices.as_chunks::<3>().0.iter().map(|v| v.map(f64::from)).collect();
            let indices = t.indices.as_chunks::<3>().0.to_vec();
            let shape = PartShape::new(vertices, indices).map_err(|e| Malformed(format!("object {object:?}: {e}")))?;
            (MeshSource::Triangles(shape), Affine::IDENTITY)
        }
        None => {
            if m.model.is_empty() {
                return Err(Malformed(format!("object {object:?}: neither a model nor triangles")));
            }
            if m.path.len() > MAX_PATH {
                return Err(Malformed(format!("object {object:?}: a path more than {MAX_PATH} deep")));
            }
            let Ok(rows) = <[f64; 12]>::try_from(m.to_part.as_slice()) else {
                return Err(Malformed(format!("object {object:?}: a matrix of {} numbers, not 12", m.to_part.len())));
            };
            let to_part = Affine { m: std::array::from_fn(|r| std::array::from_fn(|c| rows[r * 4 + c])) };
            if !to_part.is_valid() {
                return Err(Malformed(format!(
                    "object {object:?}: a matrix that is not finite or whose determinant is outside [1e-9, 1e9]"
                )));
            }
            (MeshSource::File { model: m.model.clone(), path: m.path.clone(), component: m.component }, to_part)
        }
    };
    Ok(Placement { kind, source, to_part, layer: m.layer, trigger: m.trigger, strut: m.strut, object: object.clone() })
}

/// KSP's report of a part's meshes in one state, checked (Decision 19: at
/// most `MAX_MESHES_PER_PART` placements, each as [`placement_from_proto`]
/// has it). Malformed if any placement is, else over the limit if any
/// placement is. `Err` says what is wrong without naming the part: the
/// caller names it by its title.
pub fn from_proto(p: &cp::PartMeshes) -> Result<(ShapeKey, Vec<Placement>), MeshesRefused> {
    let key = shape_key(p.state).ok_or_else(|| MeshesRefused::Malformed(format!("shape state {} is not one", p.state)))?;
    if p.meshes.len() > MAX_MESHES_PER_PART {
        return Err(MeshesRefused::Malformed(format!(
            "{} meshes, more than the {MAX_MESHES_PER_PART} a part may have",
            p.meshes.len()
        )));
    }
    let mut placements = Vec::with_capacity(p.meshes.len());
    let mut over = None;
    for m in &p.meshes {
        match placement_from_proto(m) {
            Ok(placement) => placements.push(placement),
            Err(e @ MeshesRefused::Malformed(_)) => return Err(e),
            Err(e @ MeshesRefused::OverLimit(_)) => over = over.or(Some(e)),
        }
    }
    match over {
        Some(e) => Err(e),
        None => Ok((key, placements)),
    }
}

/// KSP's report with every file reference the library can read replaced by
/// its triangles in the part's axes (Decision 20): run by `net.rs` before
/// the core sees the report, so that the core only ever holds triangles. A
/// placement that is not sound, or names a file the library cannot read
/// (missing, corrupt, outside GameData), stays as it was: the core refuses
/// the first and asks KSP for the second. A part with more placements than
/// a part may have is left alone (the core refuses it). The work is
/// bounded, since a peer chooses the report: at most
/// [`MAX_PLACEMENTS_PER_REPORT`] file placements are looked at, and each
/// one's triangles are counted before they are placed; once the next would
/// take more than [`MAX_TRIANGLES_PER_REPORT`] in all, resolving stops and
/// the rest stay references. Triangles go over the protocol as `float`, so
/// they are what [`MeshLibrary::resolve`] gives rounded to `f32`.
pub fn resolve_report(library: &mut MeshLibrary, report: &mut cp::ReportPartGeometry) {
    let mut budget = MAX_TRIANGLES_PER_REPORT;
    let mut examined = 0;
    'parts: for part in &mut report.meshes {
        if part.meshes.len() > MAX_MESHES_PER_PART {
            continue;
        }
        for m in &mut part.meshes {
            if m.triangles.is_some() {
                continue;
            }
            if examined == MAX_PLACEMENTS_PER_REPORT {
                break 'parts;
            }
            examined += 1;
            let Ok(placement) = placement_from_proto(m) else { continue };
            let Ok(count) = library.triangle_count(&placement) else { continue };
            if count > MAX_TRIANGLES_PER_PART {
                // `resolve` refuses it: KSP is asked, and its answer is
                // over the limit there.
                continue;
            }
            if count > budget {
                break 'parts;
            }
            let Ok(resolved) = library.resolve(&placement) else { continue };
            budget -= count;
            m.triangles = Some(cp::MeshTriangles {
                vertices: resolved.shape.vertices.iter().flat_map(|v| v.map(|c| c as f32)).collect(),
                indices: resolved.shape.triangles.iter().flatten().copied().collect(),
            });
            m.model.clear();
            m.to_part.clear();
        }
    }
}

fn shape_of(mesh: &ksp_mu::Mesh) -> PartShape {
    // Unchecked here: `PartShape::append` checks it once it is placed.
    PartShape { vertices: mesh.vertices.iter().map(|v| v.map(f64::from)).collect(), triangles: mesh.triangles.clone() }
}

/// The `component`-th mesh of `kind` on an object, in the object's space.
fn mesh_of(object: &ksp_mu::Object, kind: MeshKind, component: usize) -> Option<PartShape> {
    use ksp_mu::ColliderShape as C;
    let v = |c: [f32; 3]| c.map(f64::from);
    match kind {
        MeshKind::Renderer => (component == 0).then_some(object.mesh.as_ref()).flatten().map(shape_of),
        MeshKind::Skinned => (component == 0).then_some(object.skinned.as_ref()).flatten().map(|s| shape_of(&s.mesh)),
        _ => {
            let shape = object
                .colliders
                .iter()
                .filter(|c| collider_kind(&c.shape) == Some(kind))
                .nth(component)?;
            Some(match &shape.shape {
                C::Mesh(mesh) => shape_of(mesh),
                C::Box { center, size } => box_mesh(v(*center), v(*size)),
                C::Sphere { center, radius } => sphere_mesh(v(*center), f64::from(*radius)),
                C::Capsule { center, radius, height, direction } => {
                    capsule_mesh(v(*center), f64::from(*radius), f64::from(*height), (*direction).clamp(0, 2) as usize)
                }
                C::Wheel => return None,
            })
        }
    }
}

/// How many triangles [`mesh_of`] would give, without copying a mesh's.
fn count_of(object: &ksp_mu::Object, kind: MeshKind, component: usize) -> Option<usize> {
    match kind {
        MeshKind::Renderer => (component == 0).then_some(object.mesh.as_ref()).flatten().map(|m| m.triangles.len()),
        MeshKind::Skinned => (component == 0).then_some(object.skinned.as_ref()).flatten().map(|s| s.mesh.triangles.len()),
        _ => match &object.colliders.iter().filter(|c| collider_kind(&c.shape) == Some(kind)).nth(component)?.shape {
            ksp_mu::ColliderShape::Mesh(mesh) => Some(mesh.triangles.len()),
            // A primitive's tessellation is small.
            _ => mesh_of(object, kind, component).map(|s| s.triangles.len()),
        },
    }
}

fn collider_kind(shape: &ksp_mu::ColliderShape) -> Option<MeshKind> {
    use ksp_mu::ColliderShape as C;
    match shape {
        C::Mesh(_) => Some(MeshKind::MeshCollider),
        C::Box { .. } => Some(MeshKind::BoxCollider),
        C::Sphere { .. } => Some(MeshKind::SphereCollider),
        C::Capsule { .. } => Some(MeshKind::CapsuleCollider),
        C::Wheel => None,
    }
}

// ---- The assembly from a PART config -----------------------------------------

/// An object of the part as KSP builds it: `part`, `model` under it, and
/// the objects of each model file placed under `model`.
struct Node {
    name: String,
    parent: Option<usize>,
    /// Sibling order: a child moved under a node is its last child, as
    /// Unity's `Transform.SetParent` makes it.
    children: Vec<usize>,
    local: Affine,
    active: bool,
    /// The model file and object this node is, if it is one.
    object: Option<(usize, u32)>,
}

struct Tree {
    nodes: Vec<Node>,
    /// The model files placed, by the index the nodes hold.
    models: Vec<(String, Arc<ksp_mu::Model>)>,
}

const PART: usize = 0;
const MODEL: usize = 1;

impl Tree {
    fn new(scale: f64) -> Tree {
        let node = |name: &str, parent, local| Node { name: name.to_string(), parent, children: Vec::new(), local, active: true, object: None };
        let model = node("model", Some(PART), Affine::from_trs([0.0; 3], [0.0, 0.0, 0.0, 1.0], [scale; 3]));
        let mut part = node("part", None, Affine::IDENTITY);
        part.children.push(MODEL);
        Tree { nodes: vec![part, model], models: Vec::new() }
    }

    /// Every object of a model file: its root object as the node `root`,
    /// which keeps its own name and transform (KSP's, not the file's), the
    /// rest below it with their own.
    fn place(&mut self, url: &str, model: Arc<ksp_mu::Model>, root: usize) {
        let m = self.models.len();
        let mut index_of: Vec<usize> = Vec::with_capacity(model.objects.len());
        for (i, object) in model.objects.iter().enumerate() {
            let at = match object.parent {
                None => {
                    self.nodes[root].object = Some((m, i as u32));
                    root
                }
                Some(parent) => {
                    let parent = index_of[parent as usize];
                    self.nodes.push(Node {
                        name: object.name.clone(),
                        parent: Some(parent),
                        children: Vec::new(),
                        local: object_local(object),
                        active: true,
                        object: Some((m, i as u32)),
                    });
                    let at = self.nodes.len() - 1;
                    self.nodes[parent].children.push(at);
                    at
                }
            };
            index_of.push(at);
        }
        self.models.push((url.to_string(), model));
    }

    fn new_child(&mut self, parent: usize, name: String) -> usize {
        self.nodes.push(Node { name, parent: Some(parent), children: Vec::new(), local: Affine::IDENTITY, active: true, object: None });
        let at = self.nodes.len() - 1;
        self.nodes[parent].children.push(at);
        at
    }

    fn reparent(&mut self, node: usize, parent: usize) {
        if let Some(old) = self.nodes[node].parent {
            self.nodes[old].children.retain(|&c| c != node);
        }
        self.nodes[node].parent = Some(parent);
        self.nodes[parent].children.push(node);
    }

    /// Unity's `Transform.Find(path)` from `from`: `/`-separated names,
    /// each the first child of that name.
    fn find_path(&self, from: usize, path: &str) -> Option<usize> {
        let mut at = from;
        for step in path.split('/') {
            at = *self.nodes[at].children.iter().find(|&&c| self.nodes[c].name == step)?;
        }
        Some(at)
    }

    /// `from` and everything below it, depth first in sibling order (what
    /// `GetComponentsInChildren<Transform>` lists).
    fn walk(&self, from: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = vec![from];
        while let Some(at) = stack.pop() {
            out.push(at);
            stack.extend(self.nodes[at].children.iter().rev());
        }
        out
    }

    fn to_part(&self, node: usize) -> Affine {
        let mut m = self.nodes[node].local;
        let mut at = node;
        while let Some(parent) = self.nodes[at].parent {
            m = self.nodes[parent].local.then(&m);
            at = parent;
        }
        m
    }
}

/// An object's local transform from its file, as Unity builds it: the
/// quaternion normalised (a zero quaternion is no rotation).
fn object_local(o: &ksp_mu::Object) -> Affine {
    let q = o.rotation.map(f64::from);
    let n = q.iter().map(|c| c * c).sum::<f64>().sqrt();
    let rotation = if n > 0.0 && n.is_finite() { q.map(|c| c / n) } else { [0.0, 0.0, 0.0, 1.0] };
    Affine::from_trs(o.position.map(f64::from), rotation, o.scale.map(f64::from))
}

/// Unity's `Quaternion.Euler(x, y, z)`, degrees: about Z, then X, then Y
/// (`q = q_y · q_x · q_z`).
pub fn euler(degrees: V3) -> [f64; 4] {
    let axis = |a: usize, deg: f64| {
        let half = deg.to_radians() / 2.0;
        let mut q = [0.0, 0.0, 0.0, half.cos()];
        q[a] = half.sin();
        Pose { position: [0.0; 3], rotation: q }
    };
    axis(1, degrees[1]).then(&axis(0, degrees[0])).then(&axis(2, degrees[2])).rotation
}

/// A config value as a vector, as `ConfigNode.ParseVector3`
/// (`ConfigNode.cs` lines 7673–7695): split on commas, spaces and tabs,
/// empty entries dropped; anything but three entries is the zero vector,
/// with a warning, as stock logs one. An entry that is not a number, where
/// stock's `float.Parse` would throw and lose the part, is also zero here,
/// with a warning.
fn vector(node: &ksp_cfg::Node, key: &str, warnings: &mut Vec<String>, what: &str) -> Option<V3> {
    let text = node.get(key)?;
    let entries: Vec<&str> = text.split([',', ' ', '\t']).filter(|e| !e.is_empty()).collect();
    let numbers: Option<Vec<f64>> = entries.iter().map(|e| ksp_cfg::number(e)).collect();
    match numbers.as_deref() {
        Some(&[x, y, z]) => Some([x, y, z]),
        _ => {
            warnings.push(format!("{what}: `{key} = {text}` is not three numbers; it is taken as 0, 0, 0"));
            Some([0.0; 3])
        }
    }
}

/// How KSP builds a part's model from its `PART` config, in its `FIXED`
/// state (Decision 2): the meshes of the model and where each sits in the
/// part, and warnings for what could not be placed. `config_dir_url` is
/// the GameData URL of the directory the config is in; `dir_models` the
/// models in it ([`MeshLibrary::models_in`]).
///
/// Mirrors `PartLoader.ParsePart` (`rescaleFactor`, default 1.25, lines
/// 1768–1783), `PartLoader.CompileModel` (lines 5826–6232) and
/// `Install.TakeOver` (the base variant's objects, engine shrouds off).
/// `canopy`, a parachute's `canopy_transform`, names objects left out with
/// everything under them: the canopy is a term of the model, not a shape
/// (aero Decision 14), as KSP hides it on the prefab.
pub fn assemble_from_config(
    part: &ksp_cfg::Node,
    config_dir_url: &str,
    dir_models: &[String],
    library: &mut MeshLibrary,
    canopy: Option<&str>,
) -> (Vec<Placement>, Vec<String>) {
    let what = format!("part {:?}", part.get("name").unwrap_or_default());
    let mut warnings = Vec::new();
    let scale = match part.get("rescaleFactor") {
        None => DEFAULT_RESCALE_FACTOR,
        Some(text) => match ksp_cfg::number(text).filter(|s| *s > 0.0) {
            Some(s) => s,
            None => {
                warnings.push(format!("{what}: `rescaleFactor = {text}` is not a positive number; {DEFAULT_RESCALE_FACTOR} is used"));
                DEFAULT_RESCALE_FACTOR
            }
        },
    };
    let mut tree = Tree::new(scale);
    let model_nodes: Vec<&ksp_cfg::Node> = part.nodes_named("MODEL").collect();
    if model_nodes.is_empty() {
        // No MODEL node: the model in the config's own directory, made the
        // `model` object itself, at the origin with the part's scale
        // (lines 6180–6232; `mesh =` is not read by KSP 1.12). KSP takes the
        // first model `GameDatabase` loaded from the directory, which is
        // the file system's order: here the first by name.
        match dir_models {
            [] => warnings.push(format!("{what}: no MODEL node and no model in its directory {config_dir_url:?}")),
            [first, rest @ ..] => {
                if !rest.is_empty() {
                    warnings.push(format!("{what}: no MODEL node and {} models in its directory {config_dir_url:?}; {first:?} is used", dir_models.len()));
                }
                match library.model(first) {
                    Ok(model) => tree.place(first, model, MODEL),
                    Err(e) => warnings.push(format!("{what}: its model cannot be read: {e}")),
                }
            }
        }
    }
    for node in model_nodes {
        // Lines 5856–6030.
        let Some(url) = node.get("model").map(str::trim) else {
            warnings.push(format!("{what}: a MODEL node names no model"));
            continue;
        };
        let model = match library.model(url) {
            Ok(model) => model,
            Err(e) => {
                warnings.push(format!("{what}: model {url:?} cannot be read, and is left out: {e}"));
                continue;
            }
        };
        // Its root goes under `model` as `<url>(Clone)`, then under what
        // `parent` finds from `model` if anything (`NestToParent` resets its
        // position and rotation), then takes `name`, `scale` (default 1),
        // `position` and `rotation`.
        let root = tree.new_child(MODEL, format!("{url}(Clone)"));
        if let Some(parent) = node.get("parent") {
            if let Some(found) = tree.find_path(MODEL, parent) {
                if found != root {
                    tree.reparent(root, found);
                }
            }
        }
        if let Some(name) = node.get("name") {
            tree.nodes[root].name = name.to_string();
        }
        let scale = vector(node, "scale", &mut warnings, &what).unwrap_or([1.0; 3]);
        let position = vector(node, "position", &mut warnings, &what).unwrap_or([0.0; 3]);
        let rotation = vector(node, "rotation", &mut warnings, &what).map_or([0.0, 0.0, 0.0, 1.0], euler);
        tree.nodes[root].local = Affine::from_trs(position, rotation, scale);
        tree.place(url, model, root);
    }

    // The base variant's objects on or off (`PartVariant.UpdateModel` from
    // `model`, each name the first object of that name, depth first).
    // `ModulePartVariants.OnLoad` (lines 1355–1395): with a `baseVariant`
    // the part's base variant is the one of that name, or the first where
    // none has it (`GetVariantIndex`, lines 735–760, answers 0); with none,
    // a variant made of the part itself goes in at index 0, with no
    // objects to switch, so nothing is switched.
    for module in part.nodes_named("MODULE").filter(|m| m.get("name").map(str::trim) == Some("ModulePartVariants")) {
        let Some(base) = module.get("baseVariant").map(str::trim) else { continue };
        let variants: Vec<&ksp_cfg::Node> = module.nodes_named("VARIANT").collect();
        let Some(chosen) = variants.iter().find(|v| v.get("name").map(str::trim) == Some(base)).or(variants.first()) else { continue };
        for objects in chosen.nodes_named("GAMEOBJECTS") {
            for (name, state) in &objects.values {
                let active = match state.trim().to_ascii_lowercase().as_str() {
                    "true" => true,
                    "false" => false,
                    _ => {
                        warnings.push(format!("{what}: variant object `{name} = {state}` is neither true nor false"));
                        continue;
                    }
                };
                if let Some(at) = tree.walk(MODEL).into_iter().find(|&n| tree.nodes[n].name == name.trim()) {
                    tree.nodes[at].active = active;
                }
            }
        }
    }
    // Every engine shroud off, as `Install.TakeOver` takes each off: every
    // object of every name in `jettisonName`.
    for module in part.nodes_named("MODULE").filter(|m| m.get("name").map(str::trim) == Some("ModuleJettison")) {
        for name in module.get_all("jettisonName").flat_map(|list| list.split(',')).map(str::trim).filter(|n| !n.is_empty()) {
            for at in tree.walk(MODEL) {
                if tree.nodes[at].name == name {
                    tree.nodes[at].active = false;
                }
            }
        }
    }

    // A parachute's canopy off, every object of its name.
    if let Some(name) = canopy.filter(|n| !n.is_empty()) {
        for at in tree.walk(MODEL) {
            if tree.nodes[at].name == name {
                tree.nodes[at].active = false;
            }
        }
    }

    // Each object that is active, its parents too, gives its meshes.
    let mut placements = Vec::new();
    let mut stack = vec![MODEL];
    while let Some(at) = stack.pop() {
        let node = &tree.nodes[at];
        if !node.active {
            continue;
        }
        stack.extend(node.children.iter().rev());
        let Some((m, index)) = node.object else { continue };
        let (url, model) = &tree.models[m];
        let object = &model.objects[index as usize];
        let to_part = tree.to_part(at);
        let path = model.path(index);
        let mut push = |kind: MeshKind, component: u32, trigger: bool| {
            placements.push(Placement {
                kind,
                source: MeshSource::File { model: url.clone(), path: path.clone(), component },
                to_part,
                layer: object.layer,
                trigger,
                strut: false,
                object: object.name.clone(),
            })
        };
        // A MeshFilter with no renderer is left out (FAR's
        // `ignoreIfNoRenderer`).
        if object.mesh.is_some() && object.renderer {
            push(MeshKind::Renderer, 0, false);
        }
        if object.skinned.is_some() {
            push(MeshKind::Skinned, 0, false);
        }
        let mut counts: BTreeMap<MeshKind, u32> = BTreeMap::new();
        for collider in &object.colliders {
            let Some(kind) = collider_kind(&collider.shape) else { continue };
            let n = counts.entry(kind).or_insert(0);
            push(kind, *n, collider.trigger);
            *n += 1;
        }
    }
    if placements.len() > MAX_MESHES_PER_PART {
        warnings.push(format!("{what}: {} meshes, more than the {MAX_MESHES_PER_PART} a part may have; it has no shape", placements.len()));
        placements.clear();
    }
    (placements, warnings)
}

// ---- Colliders ------------------------------------------------------------------

/// A part's colliders for the physics (design §5.2): each collider mesh
/// that is not a trigger (mesh, box, sphere and capsule colliders), as
/// its own triangles in the part's axes, whatever FAR's choice for the air
/// is ([`choose`]). Empty meshes are left out, and those of a landing leg's
/// strut, which is a body of its own there (`physics::leg_specs`).
pub fn colliders(meshes: &[Resolved]) -> Vec<PartShape> {
    meshes.iter().filter(|m| m.kind.is_collider() && !m.trigger && !m.strut && !m.shape.is_empty()).map(|m| m.shape.clone()).collect()
}

// ---- FAR's choice --------------------------------------------------------------

fn union_bounds<'a>(shapes: impl Iterator<Item = &'a PartShape>) -> Option<(V3, V3)> {
    let mut out: Option<(V3, V3)> = None;
    for (lo, hi) in shapes.filter_map(PartShape::bounds) {
        out = Some(match out {
            None => (lo, hi),
            Some((a, b)) => (std::array::from_fn(|i| a[i].min(lo[i])), std::array::from_fn(|i| b[i].max(hi[i]))),
        });
    }
    out
}

/// FAR's choice of colliders or renderers (Decision 2, study §1.1.3), and
/// the union of the chosen meshes' triangles in the part's axes.
///
/// Renderer bounds: renderers, skinned meshes and mesh colliders, those on
/// the TransparentFX layer left out. Collider bounds: mesh, box, sphere and
/// capsule colliders that are not triggers. The colliders are used when
/// they roughly cover the renderers: footprint `Rx·Rz < 1.6·Cx·Cz`, height
/// `Ry < 1.2·Cy` and centres less than 0.3 m apart; else the renderers. A
/// part with only one of the two uses that one. `Err` for a part whose
/// chosen meshes hold more than `MAX_TRIANGLES_PER_PART` triangles
/// (Decision 19: refused, not cut down), saying how many; the caller names
/// the part.
pub fn choose(meshes: &[Resolved]) -> Result<PartShape, String> {
    let renderers: Vec<&Resolved> =
        meshes.iter().filter(|m| matches!(m.kind, MeshKind::Renderer | MeshKind::Skinned | MeshKind::MeshCollider) && m.layer != TRANSPARENT_FX_LAYER).collect();
    let colliders: Vec<&Resolved> = meshes.iter().filter(|m| m.kind.is_collider() && !m.trigger).collect();
    let r = union_bounds(renderers.iter().map(|m| &m.shape));
    let c = union_bounds(colliders.iter().map(|m| &m.shape));
    let use_colliders = match (r, c) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some((rlo, rhi)), Some((clo, chi))) => {
            let rs: V3 = std::array::from_fn(|i| rhi[i] - rlo[i]);
            let cs: V3 = std::array::from_fn(|i| chi[i] - clo[i]);
            let apart: f64 = (0..3).map(|i| ((rhi[i] + rlo[i]) / 2.0 - (chi[i] + clo[i]) / 2.0).powi(2)).sum::<f64>().sqrt();
            rs[0] * rs[2] < 1.6 * cs[0] * cs[2] && rs[1] < 1.2 * cs[1] && apart < 0.3
        }
    };
    let chosen = if use_colliders { colliders } else { renderers };
    let triangles: usize = chosen.iter().map(|m| m.shape.triangles.len()).sum();
    if triangles > MAX_TRIANGLES_PER_PART {
        return Err(format!("its meshes have {triangles} triangles, more than the {MAX_TRIANGLES_PER_PART} a part may have"));
    }
    let mut shape = PartShape::default();
    for m in chosen {
        shape.append(&m.shape, &Affine::IDENTITY).map_err(|e| e.to_string())?;
    }
    Ok(shape)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euler_turns_about_z_then_x_then_y() {
        let p = |q: [f64; 4], v: V3| Pose { position: [0.0; 3], rotation: q }.rotate(v);
        let close = |a: V3, b: V3| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-12);
        // Unity: Quaternion.Euler(0, 90, 0) * right == back (−Z).
        assert!(close(p(euler([0.0, 90.0, 0.0]), [1.0, 0.0, 0.0]), [0.0, 0.0, -1.0]));
        // Z first: (90, 0, 90) takes X to Y (about Z), then to Z (about X).
        assert!(close(p(euler([90.0, 0.0, 90.0]), [1.0, 0.0, 0.0]), [0.0, 0.0, 1.0]));
    }

    #[test]
    fn urls_are_checked_by_their_words() {
        for bad in ["", "../x", "a/../b", "/etc/passwd", "a\\b", "a\0b", "./a", "a//b"] {
            assert!(check_url(bad).is_err(), "{bad:?}");
        }
        assert!(check_url("Squad/Parts/FuelTank/Size1_Tanks/Size1Tank_03").is_ok());
    }
}
