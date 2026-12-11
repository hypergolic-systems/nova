//! A stand-in for KSP's editor: the assembly half of the craft document
//! (docs/architecture.md §9).
//!
//! It holds what the real editor holds, a forest of parts: the craft, and
//! subtrees the player has pulled off and is holding. Every operation the
//! player can make there is a method; [`Editor::sync`] then does what the
//! mod does after each change: reports the whole structure and writes the
//! ids the server answers with onto its parts.
//!
//! Parts are named by [`Key`], this editor's own handle (the `Part` object
//! in KSP), never by the server's id: a part has no id until the server has
//! answered the report that first showed it.

use std::collections::BTreeMap;

use anyhow::{anyhow, bail, Result};
use nova_proto::control as cp;
use nova_proto::save as pb;

use crate::client::ScriptedClient;

pub type Key = u32;

#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub name: String,
    /// The server's id; 0 until it has given one.
    pub id: u32,
    pub parent: Option<Key>,
    pub children: Vec<Key>,
    /// Pose in the editor's frame, relative to the root of its tree.
    pub position: Option<pb::Vec3>,
    pub rotation: Option<pb::Quat>,
    pub attachment: Option<pb::Attachment>,
    pub symmetry: Vec<Key>,
}

#[derive(Clone, Debug, Default)]
pub struct Editor {
    pub name: String,
    pub parts: BTreeMap<Key, Held>,
    /// The craft's root.
    pub root: Option<Key>,
    /// Roots of the subtrees that are not attached to the craft.
    pub loose: Vec<Key>,
    /// Height of the root above the craft's lowest point, if "measured".
    pub root_height: f64,
    next: Key,
    /// The keys of the last report, in its order.
    reported: Vec<Key>,
}

impl Editor {
    pub fn new(name: &str) -> Self {
        Editor { name: name.to_string(), next: 1, ..Default::default() }
    }

    fn make(&mut self, name: &str) -> Key {
        let key = self.next;
        self.next += 1;
        self.parts.insert(
            key,
            Held { name: name.to_string(), id: 0, parent: None, children: vec![], position: None, rotation: None, attachment: None, symmetry: vec![] },
        );
        key
    }

    /// Take a new part from the parts list. With an empty editor it is the
    /// craft's root; otherwise it is held, unattached.
    pub fn pick(&mut self, name: &str) -> Key {
        let key = self.make(name);
        if self.root.is_none() && self.parts.len() == 1 {
            self.root = Some(key);
        } else {
            self.loose.push(key);
        }
        key
    }

    /// Take a new part and attach it.
    pub fn add(&mut self, name: &str, parent: Key) -> Key {
        let key = self.pick(name);
        self.attach(key, parent).expect("attach a new part");
        key
    }

    /// The server's id of a part.
    pub fn id(&self, key: Key) -> u32 {
        self.parts.get(&key).map_or(0, |p| p.id)
    }

    pub fn ids(&self, keys: &[Key]) -> Vec<u32> {
        keys.iter().map(|k| self.id(*k)).collect()
    }

    /// Where a part sits and how it is attached.
    pub fn place(&mut self, key: Key, position: [f32; 3], attachment: Option<pb::Attachment>) {
        if let Some(p) = self.parts.get_mut(&key) {
            p.position = Some(pb::Vec3 { x: position[0], y: position[1], z: position[2] });
            p.rotation = Some(pb::Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 });
            p.attachment = attachment;
        }
    }

    pub fn subtree(&self, key: Key) -> Vec<Key> {
        let mut out = vec![key];
        let mut i = 0;
        while i < out.len() {
            if let Some(p) = self.parts.get(&out[i]) {
                out.extend(p.children.iter().copied());
            }
            i += 1;
        }
        out
    }

    /// Pull a part and everything on it off the craft: it is now held.
    pub fn detach(&mut self, key: Key) -> Result<()> {
        let parent = self.parts.get(&key).and_then(|p| p.parent).ok_or_else(|| anyhow!("part {key} is not attached"))?;
        if let Some(p) = self.parts.get_mut(&parent) {
            p.children.retain(|c| *c != key);
        }
        if let Some(p) = self.parts.get_mut(&key) {
            p.parent = None;
        }
        self.loose.push(key);
        Ok(())
    }

    /// Attach a held subtree to a part.
    pub fn attach(&mut self, key: Key, parent: Key) -> Result<()> {
        if !self.loose.contains(&key) {
            bail!("part {key} is not held");
        }
        if self.subtree(key).contains(&parent) || !self.parts.contains_key(&parent) {
            bail!("part {key} cannot be attached to {parent}");
        }
        self.loose.retain(|k| *k != key);
        if let Some(p) = self.parts.get_mut(&key) {
            p.parent = Some(parent);
        }
        if let Some(p) = self.parts.get_mut(&parent) {
            p.children.push(key);
        }
        Ok(())
    }

    /// Delete a part and everything on it (held, or straight off the
    /// craft).
    pub fn delete(&mut self, key: Key) {
        if let Some(parent) = self.parts.get(&key).and_then(|p| p.parent) {
            if let Some(p) = self.parts.get_mut(&parent) {
                p.children.retain(|c| *c != key);
            }
        }
        self.loose.retain(|k| *k != key);
        let gone = self.subtree(key);
        for k in &gone {
            self.parts.remove(k);
        }
        if self.root.is_some_and(|r| gone.contains(&r)) {
            self.root = None;
        }
        for p in self.parts.values_mut() {
            p.symmetry.retain(|k| !gone.contains(k));
        }
    }

    /// Copy a subtree; the copy is held. Returns the copy's keys in the
    /// order of [`Self::subtree`] of the original.
    pub fn copy(&mut self, key: Key) -> Vec<Key> {
        let originals = self.subtree(key);
        let mut copies: BTreeMap<Key, Key> = BTreeMap::new();
        for k in &originals {
            let name = self.parts[k].name.clone();
            let copy = self.make(&name);
            copies.insert(*k, copy);
        }
        for k in &originals {
            let original = self.parts[k].clone();
            let copy = self.parts.get_mut(&copies[k]).expect("the copy");
            copy.position = original.position;
            copy.rotation = original.rotation;
            copy.attachment = original.attachment;
            copy.children = original.children.iter().map(|c| copies[c]).collect();
            copy.parent = if *k == key { None } else { original.parent.map(|p| copies[&p]) };
        }
        self.loose.push(copies[&key]);
        originals.iter().map(|k| copies[k]).collect()
    }

    /// Mark parts as one symmetry group.
    pub fn symmetric(&mut self, keys: &[Key]) {
        for k in keys {
            if let Some(p) = self.parts.get_mut(k) {
                p.symmetry = keys.iter().copied().filter(|o| o != k).collect();
            }
        }
    }

    /// Make another part of the craft its root.
    pub fn set_root(&mut self, key: Key) -> Result<()> {
        let Some(old) = self.root else { bail!("there is no craft") };
        if !self.subtree(old).contains(&key) {
            bail!("part {key} is not part of the craft");
        }
        // Turn every link on the way from the new root to the old around.
        let mut child = key;
        let mut parent = self.parts[&key].parent;
        if let Some(p) = self.parts.get_mut(&key) {
            p.parent = None;
        }
        while let Some(p) = parent {
            let next = self.parts[&p].parent;
            if let Some(part) = self.parts.get_mut(&p) {
                part.children.retain(|c| *c != child);
                part.parent = Some(child);
            }
            if let Some(part) = self.parts.get_mut(&child) {
                part.children.push(p);
            }
            child = p;
            parent = next;
        }
        self.root = Some(key);
        Ok(())
    }

    /// What the mod sends after a change: everything held, the craft first.
    pub fn report(&mut self) -> cp::StructureChanged {
        let mut order: Vec<(Key, bool)> = Vec::new();
        if let Some(root) = self.root {
            order.extend(self.subtree_parents_first(root).into_iter().map(|k| (k, false)));
        }
        for l in self.loose.clone() {
            order.extend(self.subtree_parents_first(l).into_iter().map(|k| (k, true)));
        }
        let index: BTreeMap<Key, usize> = order.iter().enumerate().map(|(i, (k, _))| (*k, i)).collect();
        self.reported = order.iter().map(|(k, _)| *k).collect();
        cp::StructureChanged {
            name: self.name.clone(),
            root_height: self.root_height,
            parts: order
                .iter()
                .map(|(k, loose)| {
                    let p = &self.parts[k];
                    cp::EditorPart {
                        id: p.id,
                        part_name: p.name.clone(),
                        parent: p.parent.map_or(-1, |parent| index[&parent] as i32),
                        loose: *loose && p.parent.is_none(),
                        position: p.position.clone(),
                        rotation: p.rotation.clone(),
                        attachment: p.attachment.clone(),
                        symmetry: p.symmetry.iter().filter_map(|s| index.get(s)).map(|i| *i as u32).collect(),
                        mirror: false,
                    }
                })
                .collect(),
        }
    }

    /// Depth first, a part's children in the order they were attached.
    fn subtree_parents_first(&self, key: Key) -> Vec<Key> {
        let mut out = Vec::new();
        let mut stack = vec![key];
        while let Some(k) = stack.pop() {
            out.push(k);
            if let Some(p) = self.parts.get(&k) {
                stack.extend(p.children.iter().rev().copied());
            }
        }
        out
    }

    /// Write the ids the server answered the last report with.
    pub fn take_ids(&mut self, ids: &[u32]) -> Result<()> {
        if ids.len() != self.reported.len() {
            bail!("the server answered {} ids for a report of {} parts", ids.len(), self.reported.len());
        }
        for (key, id) in self.reported.iter().zip(ids) {
            if *id == 0 {
                bail!("the server gave part {key} id 0");
            }
            if let Some(p) = self.parts.get_mut(key) {
                p.id = *id;
            }
        }
        Ok(())
    }

    /// Report, and take the ids. Returns the document's revision.
    pub fn sync(&mut self, client: &mut ScriptedClient) -> Result<u64> {
        let report = self.report();
        let answer = client.structure_changed(report)?;
        self.take_ids(&answer.part_ids)?;
        Ok(answer.revision)
    }
}
