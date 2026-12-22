//! Ground kept from a real KSP: the launch site's scenery, the terrain
//! quads and the shapes of the parts it reported, for flights over KSP's
//! own ground with no KSP.
//!
//! It is stock's data. It is made at runtime from a KSP run's journal,
//! stays on the machine that made it (`target/`) and is never checked in.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Context, Result};
use nova_proto::control::{self as cp, command::Op};
use nova_proto::journal as pj;
use nova_server::ground::QuadKey;
use prost::Message as _;

/// What a KSP sent of its world. A client flying over one with no quads, no
/// scenery or no shapes uses the synthetic world's for them.
#[derive(Clone, Debug, Default)]
pub struct KeptGround {
    /// Each body's quads. Of several versions of one, the first: the one
    /// the server keeps.
    pub quads: BTreeMap<(u32, QuadKey), cp::TerrainQuad>,
    pub scenery: BTreeMap<String, cp::Scenery>,
    /// What that KSP reported at its start: its bodies (whose quads are laid
    /// out as its own), launch sites, and parts with their attach nodes.
    pub install: Option<cp::ReportInstall>,
    /// The parts' actuators and meshes as KSP last reported them.
    pub geometry: Option<cp::ReportPartGeometry>,
}

fn key_of(k: &cp::QuadKey) -> QuadKey {
    QuadKey { face: k.face, level: k.level, x: k.x, y: k.y }
}

impl KeptGround {
    /// Everything of it that `records`, a journal's, hold: what the core
    /// had at the load, and what KSP sent after.
    pub fn take(&mut self, records: &[pj::Record]) {
        for r in records {
            match &r.kind {
                Some(pj::record::Kind::Header(h)) => {
                    for change in h.catalog.iter().flat_map(|c| &c.changes) {
                        match &change.kind {
                            Some(pj::catalog_change::Kind::Geometry(g)) => self.take_geometry(g),
                            Some(pj::catalog_change::Kind::Install(i)) => self.install = i.report.clone(),
                            None => {}
                        }
                    }
                    let Some(c) = &h.carried else { continue };
                    for q in &c.terrain {
                        let vertices = q.vertices.chunks_exact(3).map(|v| cp::Vec3d { x: v[0], y: v[1], z: v[2] }).collect();
                        let key = cp::QuadKey { face: q.face, level: q.level, x: q.x, y: q.y };
                        self.add_quad(q.body, cp::TerrainQuad { key: Some(key), vertices, triangles: q.triangles.clone() });
                    }
                    for s in &c.scenery {
                        let vertices = s.vertices.chunks_exact(3).map(|v| cp::Vec3d { x: v[0], y: v[1], z: v[2] }).collect();
                        self.add_scenery(cp::Scenery { site: s.site.clone(), vertices, triangles: s.triangles.clone(), facilities: s.facilities.clone(), name: s.name.clone() });
                    }
                }
                Some(pj::record::Kind::Input(i)) => {
                    let Some(pj::input::Kind::Control(m)) = &i.kind else { continue };
                    let Some(cp::client_to_server::Kind::Command(c)) = &m.kind else { continue };
                    match &c.op {
                        Some(Op::TerrainQuads(t)) => t.quads.iter().for_each(|q| self.add_quad(t.body, q.clone())),
                        Some(Op::Scenery(s)) => self.add_scenery(s.clone()),
                        Some(Op::ReportPartGeometry(g)) => self.take_geometry(g),
                        Some(Op::ReportInstall(i)) => self.install = Some(i.clone()),
                        _ => {}
                    }
                }
                None => {}
            }
        }
    }

    pub fn add_quad(&mut self, body: u32, quad: cp::TerrainQuad) {
        if let Some(key) = quad.key.as_ref().map(key_of) {
            self.quads.entry((body, key)).or_insert(quad);
        }
    }

    /// A site's scenery. What a KSP sent before scenery had names is given
    /// one: the server takes none without.
    pub fn add_scenery(&mut self, s: cp::Scenery) {
        let s = if s.name.is_empty() { crate::ground::named(s) } else { s };
        self.scenery.insert(s.site.clone(), s);
    }

    /// A report's actuators, and its meshes part by part: a later report
    /// may be only the triangles the server asked for (SendMeshes).
    fn take_geometry(&mut self, g: &cp::ReportPartGeometry) {
        let kept = self.geometry.get_or_insert_with(Default::default);
        if !g.parts.is_empty() {
            kept.parts = g.parts.clone();
        }
        for m in &g.meshes {
            kept.meshes.retain(|k| (&k.name, &k.variant, k.state) != (&m.name, &m.variant, m.state));
            kept.meshes.push(m.clone());
        }
    }

    /// Whether there is enough of it to fly from a launch site.
    pub fn usable(&self) -> bool {
        !self.quads.is_empty() && !self.scenery.is_empty() && self.geometry.is_some() && self.install.is_some()
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut bodies: BTreeMap<u32, cp::TerrainQuads> = BTreeMap::new();
        for ((body, _), q) in &self.quads {
            bodies.entry(*body).or_insert_with(|| cp::TerrainQuads { request_id: 0, body: *body, quads: vec![] }).quads.push(q.clone());
        }
        // A command a file: they are what KSP sent.
        let ops = self.install.clone().map(Op::ReportInstall).into_iter().chain(bodies.into_values().map(Op::TerrainQuads).chain(self.scenery.values().cloned().map(Op::Scenery))).chain(self.geometry.clone().map(Op::ReportPartGeometry));
        let mut out = Vec::new();
        for op in ops {
            cp::Command { id: 0, op: Some(op) }.encode_length_delimited(&mut out)?;
        }
        let part = dir.join("ground.part");
        std::fs::write(&part, out).with_context(|| format!("writing {}", part.display()))?;
        std::fs::rename(&part, dir.join(FILE))?;
        Ok(())
    }

    /// What is kept in `dir`; `None` if nothing is.
    pub fn load(dir: &Path) -> Result<Option<KeptGround>> {
        let path = dir.join(FILE);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let mut kept = KeptGround::default();
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            let c = cp::Command::decode_length_delimited(&mut rest).with_context(|| format!("{} is not kept ground", path.display()))?;
            match c.op {
                Some(Op::TerrainQuads(t)) => t.quads.into_iter().for_each(|q| kept.add_quad(t.body, q)),
                Some(Op::Scenery(s)) => kept.add_scenery(s),
                Some(Op::ReportPartGeometry(g)) => kept.geometry = Some(g),
                Some(Op::ReportInstall(i)) => kept.install = Some(i),
                _ => bail!("{} holds something that is not ground", path.display()),
            }
        }
        Ok(Some(kept))
    }

    /// Its bodies, as the server makes them of the report.
    pub fn bodies(&self) -> Result<Vec<nova_sim::Body>> {
        let install = self.install.as_ref().context("the kept ground has no install report")?;
        nova_server::catalog::bodies_from_proto(&install.bodies).map_err(anyhow::Error::msg)
    }

    /// The launch sites it reported.
    pub fn sites(&self) -> Vec<nova_server::catalog::LaunchSite> {
        let sites = self.install.iter().flat_map(|i| &i.launch_sites);
        sites.map(|s| nova_server::catalog::LaunchSite { name: s.name.clone(), body: s.body, latitude: s.latitude, longitude: s.longitude, altitude: s.altitude }).collect()
    }

    /// KSP's answer to `w`, if every quad of it was kept.
    pub fn answer(&self, w: &cp::TerrainWanted) -> Result<cp::TerrainQuads> {
        let quads = w
            .quads
            .iter()
            .map(|k| self.quads.get(&(w.body, key_of(k))).cloned().with_context(|| format!("the kept ground has no quad {k:?} of body {}", w.body)))
            .collect::<Result<_>>()?;
        Ok(cp::TerrainQuads { request_id: w.request_id, body: w.body, quads })
    }
}

const FILE: &str = "ground.nvk";

#[cfg(test)]
mod tests {
    use super::*;

    /// What a KSP sent before scenery had names is still taken by a server:
    /// it gets a name the server accepts, the same each time; a name it came
    /// with stays.
    #[test]
    fn kept_scenery_always_has_a_name() {
        let dir = std::env::temp_dir().join(format!("nova-kept-{}", std::process::id()));
        let bare = cp::Scenery { site: "Old".into(), triangles: vec![0, 1, 2], ..Default::default() };
        let own = cp::Scenery { site: "New".into(), name: vec![7; 32], ..bare.clone() };
        std::fs::create_dir_all(&dir).unwrap();
        // As an old file holds it: written past `add_scenery`.
        let old = KeptGround { scenery: [bare, own].into_iter().map(|s| (s.site.clone(), s)).collect(), ..Default::default() };
        old.save(&dir).unwrap();
        let load = || KeptGround::load(&dir).unwrap().unwrap().scenery;
        let kept = load();
        assert!(kept.values().all(|s| nova_server::scenery_cache::is_name(&s.name)));
        assert_eq!(kept["New"].name, vec![7; 32]);
        assert_eq!(kept, load());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
