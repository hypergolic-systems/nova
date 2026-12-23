//! Launch sites' scenery, cached in the server's data directory
//! (`<data dir>/scenery/<site>.nvsc`, `proto/nova.proto` SceneryCache;
//! specs/architecture.md §5.10, D33). KSP sends a site's scenery once it
//! has built it, seconds into a flight; the server keeps what it was last
//! sent, so that a new server has the site's buildings from its first tick
//! (a landed vessel on a pad or a runway in the physics on them at once,
//! with no round trip to KSP). The cache is made at runtime from what KSP
//! sends and nothing else: no build step extracts it, and nothing of it is
//! shipped or checked in. A Scenery that differs from it (a building's
//! upgrade, another install) replaces it.
//!
//! The core does no IO: it reports each scenery it takes that differs from
//! what it had (`Output::scenery`), which the network layer writes here,
//! and is given the cache when the server starts ([`load_into`]).

use crate::core::Core;
use nova_proto::save as pb;
use prost::Message;
use std::path::{Path, PathBuf};

/// A site's scenery as the server keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneryRecord {
    pub site: String,
    pub body: u32,
    /// The facilities' levels KSP reported with it (`Scenery.facilities`).
    pub facilities: String,
    pub vertices: Vec<[f64; 3]>,
    pub triangles: Vec<u32>,
    /// What names this geometry (`Scenery.name`).
    pub name: Vec<u8>,
}

/// Whether bytes can name scenery (`OfferScenery.name`).
pub fn is_name(name: &[u8]) -> bool {
    (1..=64).contains(&name.len())
}

impl SceneryRecord {
    pub(crate) fn to_proto(&self) -> pb::SceneryCache {
        pb::SceneryCache {
            site: self.site.clone(),
            body: self.body,
            facilities: self.facilities.clone(),
            vertices: self.vertices.iter().flatten().copied().collect(),
            triangles: self.triangles.clone(),
            name: self.name.clone(),
        }
    }

    pub(crate) fn from_proto(c: pb::SceneryCache) -> Option<SceneryRecord> {
        if c.site.is_empty() || !is_name(&c.name) || c.vertices.len() % 3 != 0 {
            return None;
        }
        Some(SceneryRecord {
            site: c.site,
            body: c.body,
            facilities: c.facilities,
            vertices: c.vertices.chunks_exact(3).map(|v| [v[0], v[1], v[2]]).collect(),
            triangles: c.triangles,
            name: c.name,
        })
    }
}

/// Where a data directory keeps sites' scenery.
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("scenery")
}

/// The file a site's scenery is cached in: its name, with anything that is
/// not a letter, a digit, `-` or `_` replaced.
pub fn path(data_dir: &Path, site: &str) -> PathBuf {
    let name: String = site.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    dir(data_dir).join(format!("{name}.nvsc"))
}

/// Write a site's scenery to the cache, in place of what it held.
pub fn write(data_dir: &Path, r: &SceneryRecord) -> Result<(), crate::save::SaveError> {
    crate::save::write_atomic(&path(data_dir, &r.site), &r.to_proto().encode_to_vec())
}

/// Every site's scenery in the cache, in the order of their files' names. A
/// file that cannot be read is skipped with a warning (it is replaced when
/// KSP next sends that site's scenery).
pub fn read(data_dir: &Path) -> Vec<SceneryRecord> {
    let Ok(entries) = std::fs::read_dir(dir(data_dir)) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "nvsc")).collect();
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let record = std::fs::read(&file).ok().and_then(|b| pb::SceneryCache::decode(b.as_slice()).ok()).and_then(SceneryRecord::from_proto);
        match record {
            Some(r) => out.push(r),
            None => log::warn!(target: "ground", "the cached scenery {} cannot be read; it is ignored", file.display()),
        }
    }
    out
}

/// Give a new core the cached scenery of its data directory.
pub fn load_into(core: &mut Core) {
    let records = read(&core.data_dir().to_path_buf());
    for r in records {
        match core.restore_scenery(r) {
            Ok(site) => log::info!(target: "ground", "the scenery of {site} from the cache"),
            Err(why) => log::warn!(target: "ground", "the cached scenery is not taken: {why}"),
        }
    }
}
