//! A stand-in for KSP's editor: the assembly half of the craft document
//! (specs/architecture.md §9).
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
    /// What KSP's editor would keep besides the pose (offset and rotate
    /// tools); the stand-in only carries it.
    pub editor: Option<pb::EditorPlacement>,
    /// The part this one was made as a copy of, until the server has given
    /// it an id.
    pub copy_of: Option<Key>,
}

#[derive(Clone, Debug, Default)]
pub struct Editor {
    pub name: String,
    /// What stock's description field holds.
    pub description: String,
    pub parts: BTreeMap<Key, Held>,
    /// The craft's root.
    pub root: Option<Key>,
    /// Roots of the subtrees that are not attached to the craft.
    pub loose: Vec<Key>,
    /// Height of the root above the craft's lowest point, if "measured".
    pub root_height: f64,
    /// Where the root stands in the editor.
    pub root_position: Option<pb::Vec3>,
    /// How many of the client's SetEditorCraft directives have been
    /// carried out ([`Editor::follow`]).
    followed: usize,
    /// The same for the client's name-and-description directives.
    infos_followed: usize,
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
            Held { name: name.to_string(), id: 0, parent: None, children: vec![], position: None, rotation: None, attachment: None, symmetry: vec![], editor: None, copy_of: None },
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
            copy.editor = original.editor;
            copy.copy_of = Some(*k);
        }
        self.loose.push(copies[&key]);
        originals.iter().map(|k| copies[k]).collect()
    }

    /// Place a new part on `parent` with symmetry: `count` of them, each
    /// after the first a copy of it, as stock makes the counterparts.
    pub fn add_symmetric(&mut self, name: &str, parent: Key, count: usize) -> Vec<Key> {
        let first = self.add(name, parent);
        let mut keys = vec![first];
        for _ in 1..count {
            let copy = self.copy(first)[0];
            self.attach(copy, parent).expect("attach a counterpart");
            keys.push(copy);
        }
        self.symmetric(&keys);
        keys
    }

    /// The part the server knows by this id.
    pub fn key_of(&self, id: u32) -> Option<Key> {
        self.parts.iter().find(|(_, p)| p.id == id && id != 0).map(|(k, _)| *k)
    }

    /// The offset tool: move a part of the craft, and what is on it.
    pub fn offset(&mut self, key: Key, by: [f32; 3]) {
        for k in self.subtree(key) {
            if let Some(p) = self.parts.get_mut(&k) {
                let at = p.position.clone().unwrap_or_default();
                p.position = Some(pb::Vec3 { x: at.x + by[0], y: at.y + by[1], z: at.z + by[2] });
            }
        }
        if let Some(p) = self.parts.get_mut(&key) {
            let mut e = p.editor.clone().unwrap_or_default();
            let at = e.att_pos.clone().unwrap_or_default();
            e.att_pos = Some(pb::Vec3 { x: at.x + by[0], y: at.y + by[1], z: at.z + by[2] });
            p.editor = Some(e);
        }
    }

    /// The rotate tool: turn a part about its own axis.
    pub fn rotate(&mut self, key: Key, to: [f32; 4]) {
        if let Some(p) = self.parts.get_mut(&key) {
            let q = pb::Quat { x: to[0], y: to[1], z: to[2], w: to[3] };
            p.rotation = Some(q.clone());
            let mut e = p.editor.clone().unwrap_or_default();
            e.att_rot = Some(q);
            p.editor = Some(e);
        }
    }

    /// Hold exactly the craft the server says (SetEditorCraft), as the mod
    /// makes stock's editor hold it: the craft is rebuilt from the
    /// directive, part for part, with the server's ids. A part that was in
    /// the craft under the same id keeps its key. What is held loose stays,
    /// unless the craft now has that part: then it, and what hangs on it,
    /// is gone.
    pub fn hold(&mut self, craft: &cp::SetEditorCraft) {
        let wanted: BTreeMap<u32, usize> = craft.parts.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
        // Keys of the parts that stay themselves.
        let mut key_of: BTreeMap<u32, Key> = BTreeMap::new();
        if let Some(root) = self.root.take() {
            for k in self.subtree(root) {
                if let Some(p) = self.parts.remove(&k) {
                    if wanted.contains_key(&p.id) {
                        key_of.insert(p.id, k);
                    }
                }
            }
        }
        for l in self.loose.clone() {
            let gone: Vec<Key> = self.subtree(l).into_iter().filter(|k| self.parts.get(k).is_some_and(|p| wanted.contains_key(&p.id))).collect();
            for k in gone {
                if self.parts.contains_key(&k) {
                    self.delete(k);
                }
            }
        }
        let keys: Vec<Key> = craft
            .parts
            .iter()
            .map(|p| {
                key_of.get(&p.id).copied().unwrap_or_else(|| {
                    let key = self.next;
                    self.next += 1;
                    key
                })
            })
            .collect();
        for (i, p) in craft.parts.iter().enumerate() {
            let parent = usize::try_from(p.parent).ok().and_then(|at| keys.get(at)).copied();
            self.parts.insert(
                keys[i],
                Held {
                    name: p.part_name.clone(),
                    id: p.id,
                    parent,
                    children: craft.parts.iter().enumerate().filter(|(_, c)| c.parent == i as i32).map(|(at, _)| keys[at]).collect(),
                    position: p.position.clone(),
                    rotation: p.rotation.clone(),
                    attachment: p.attachment.clone(),
                    symmetry: p.symmetry.iter().filter_map(|s| keys.get(*s as usize)).copied().collect(),
                    editor: p.editor.clone(),
                    copy_of: None,
                },
            );
        }
        self.root = keys.first().copied();
        self.name = craft.name.clone();
        self.description = craft.description.clone();
        if craft.root_position.is_some() {
            self.root_position = craft.root_position.clone();
        }
    }

    /// What the mod does when the server says what the editor is to hold:
    /// carry out every directive not yet carried out, then report.
    pub fn follow(&mut self, client: &mut ScriptedClient) -> Result<u64> {
        self.take_directives(client)?;
        self.sync(client)
    }

    /// Carry out every directive not yet carried out, without reporting:
    /// what KSP has done by the time the player makes the next change (an
    /// undo or redo is rebuilt in stock's editor before anything is
    /// attached or detached). A change made on an editor that had not
    /// taken them would be reported against an older directive and
    /// answered SUPERSEDED.
    pub fn take_directives(&mut self, client: &mut ScriptedClient) -> Result<()> {
        client.catch_up()?;
        // Each says the whole of what to hold: the last one stands.
        if self.followed < client.editor_crafts.len() {
            let directive = client.editor_crafts[client.editor_crafts.len() - 1].clone();
            self.hold(&directive);
        }
        // The name and description as the server last gave them (with a
        // craft, or by themselves: SetCraftInfo).
        if self.infos_followed < client.craft_infos.len() {
            let info = client.craft_infos[client.craft_infos.len() - 1].clone();
            self.name = info.name;
            self.description = info.description;
        }
        self.followed = client.editor_crafts.len();
        self.infos_followed = client.craft_infos.len();
        Ok(())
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
            description: self.description.clone(),
            root_height: self.root_height,
            root_position: self.root_position.clone(),
            // Filled in as it is sent: the last directive the client
            // received (`ScriptedClient::send_command`).
            based_on: 0,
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
                        editor: p.editor.clone(),
                        // A copy says so until it has an id of its own.
                        copy_of: if p.id == 0 { p.copy_of.map_or(0, |source| self.id(source)) } else { 0 },
                        // The server does not read it in a report.
                        shape: None,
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
        // What the editor was told to hold before now it either holds
        // ([`Self::follow`]) or was told before it held anything.
        self.followed = client.editor_crafts.len();
        self.infos_followed = client.craft_infos.len();
        let report = self.report();
        let answer = client.structure_changed(report)?;
        self.take_ids(&answer.part_ids)?;
        Ok(answer.revision)
    }
}
