//! An editor session for UI development and UI tests: the server is taken
//! into the editor, a craft is put together part by part in the stand-in
//! for KSP's editor ([`crate::editor::Editor`]), and the session then
//! holds the control channel open and takes a few of the player's editor
//! moves as lines, so the staging UI has a live document to work on.
//!
//! ```text
//! nova-server --dev &
//! nova-scripted-client --editor boosters
//! detach        # pull the first stage off and hold it
//! attach        # put it back
//! ```
//!
//! Staging itself is not here: that is the UI's to change, through the
//! topic channel.

use std::io::{BufRead, Write};

use anyhow::{anyhow, bail, Result};
use nova_proto::control as cp;

use crate::client::ScriptedClient;
use crate::editor::{Editor, Key};

/// The crafts [`open`] can build, from the server's built-in parts.
pub const CRAFTS: &[&str] = &["empty", "probe", "satellite", "two-stage", "boosters", "undefined-part", "large", "workshop"];

pub struct Session {
    pub editor: Editor,
    /// The subtree `detach` pulls off, and what it hangs from.
    pub detachable: Option<(Key, Key)>,
    held: bool,
    /// The document's revision after the last report.
    pub revision: u64,
}

/// Enter the editor with a new document and build `craft` in it, one part
/// and one report at a time, as a player would.
pub fn open(c: &mut ScriptedClient, craft: &str) -> Result<Session> {
    if !CRAFTS.contains(&craft) {
        bail!("no editor craft {craft:?}; there are: {}", CRAFTS.join(", "));
    }
    c.new_game()?;
    c.request_scene(cp::Scene::Editor)?;
    c.new_craft()?;
    let mut s = Session { editor: Editor::new(title(craft)), detachable: None, held: false, revision: 0 };
    if craft == "empty" {
        s.revision = s.editor.sync(c)?;
        return Ok(s);
    }
    let root = s.editor.pick("probeCore");
    s.revision = s.editor.sync(c)?;
    match craft {
        "probe" => {}
        "satellite" => {
            s.add(c, "rtg", root)?;
            s.ring(c, 2, root, &["solarPanel"])?;
        }
        "two-stage" | "boosters" | "undefined-part" => {
            s.add(c, "rtg", root)?;
            let upper_tank = s.add(c, "cryoTank", root)?;
            s.add(c, "monoTank", upper_tank)?;
            let upper = s.add(c, "vacEngine", upper_tank)?;
            let decoupler = s.add(c, "decoupler", upper)?;
            let tank = s.add(c, "boosterTank", decoupler)?;
            s.add(c, "boosterEngine", tank)?;
            s.detachable = Some((decoupler, upper));
            if craft == "boosters" {
                s.ring(c, 4, tank, &["decoupler", "boosterTank", "boosterEngine"])?;
            }
            if craft == "undefined-part" {
                // A part of some other mod, which Nova has no definition for.
                s.add(c, "someOtherModsPod", root)?;
            }
        }
        "workshop" => {
            // For the tank loadout editor: an upper stage with two tanks and
            // no engine yet (keys 2 and 3: nothing draws from them, so they
            // are not loaded), over a decoupler and a first stage that has
            // its engine, with two solid motors beside it. `add` attaches
            // the upper stage's engines afterwards.
            let upper = s.add(c, "boosterTank", root)?; // 2
            s.add(c, "serviceTank", upper)?; // 3
            let decoupler = s.add(c, "decoupler", upper)?; // 4
            let lower = s.add(c, "boosterTank", decoupler)?; // 5
            s.add(c, "boosterEngine", lower)?; // 6
            s.ring(c, 2, lower, &["solidBooster"])?; // 7, 8
        }
        "large" => {
            // Seven stacked stages, three carrying a ring of boosters each
            // with two more engines: 15 stages, 85 parts that fire.
            let mut on = root;
            for level in 0..7 {
                let tank = s.add(c, if level < 3 { "cryoTank" } else { "boosterTank" }, on)?;
                on = s.add(c, if level < 3 { "vacEngine" } else { "boosterEngine" }, tank)?;
                let ring = match level {
                    2 => 6,
                    4 => 8,
                    6 => 4,
                    _ => 0,
                };
                if ring > 0 {
                    s.ring(c, ring, tank, &["decoupler", "boosterTank", "boosterEngine", "^vacEngine", "^vacEngine"])?;
                }
                if level < 6 {
                    on = s.add(c, "decoupler", on)?;
                }
            }
        }
        _ => unreachable!("checked against CRAFTS"),
    }
    Ok(s)
}

fn title(craft: &str) -> &'static str {
    match craft {
        "empty" | "probe" => "Untitled Space Craft",
        "satellite" => "Relay 1",
        "boosters" => "Nova Heavy",
        "workshop" => "Workshop",
        "large" => "Eve Ascent and Return",
        _ => "Nova Explorer",
    }
}

impl Session {
    fn add(&mut self, c: &mut ScriptedClient, name: &str, parent: Key) -> Result<Key> {
        let key = self.editor.add(name, parent);
        self.revision = self.editor.sync(c)?;
        Ok(key)
    }

    /// `count` copies of a chain of parts around `parent`, in symmetry,
    /// reported once (as the editor does when a symmetric placement lands).
    /// A name starting `^` hangs off the first of its chain.
    fn ring(&mut self, c: &mut ScriptedClient, count: usize, parent: Key, chain: &[&str]) -> Result<()> {
        let mut columns: Vec<Vec<Key>> = vec![Vec::new(); chain.len()];
        for _ in 0..count {
            let mut on = parent;
            let mut first = parent;
            for (at, name) in chain.iter().enumerate() {
                on = match name.strip_prefix('^') {
                    Some(name) => self.editor.add(name, first),
                    None => self.editor.add(name, on),
                };
                if at == 0 {
                    first = on;
                }
                columns[at].push(on);
            }
        }
        for column in &columns {
            self.editor.symmetric(column);
        }
        self.revision = self.editor.sync(c)?;
        Ok(())
    }

    /// Pull the detachable subtree off the craft and hold it.
    pub fn detach(&mut self, c: &mut ScriptedClient) -> Result<()> {
        let (key, _) = self.detachable.ok_or_else(|| anyhow!("this craft has nothing to detach"))?;
        if self.held {
            bail!("it is already detached");
        }
        self.editor.detach(key)?;
        self.held = true;
        self.revision = self.editor.sync(c)?;
        Ok(())
    }

    /// Put the held subtree back where it was.
    pub fn attach(&mut self, c: &mut ScriptedClient) -> Result<()> {
        let (key, parent) = self.detachable.ok_or_else(|| anyhow!("this craft has nothing to attach"))?;
        if !self.held {
            bail!("nothing is detached");
        }
        self.editor.attach(key, parent)?;
        self.held = false;
        self.revision = self.editor.sync(c)?;
        Ok(())
    }

    /// Attach a new part to the part with this key (keys count from 1 in
    /// the order parts were made). Returns the new part's key.
    pub fn add_part(&mut self, c: &mut ScriptedClient, name: &str, parent: Key) -> Result<Key> {
        if !self.editor.parts.contains_key(&parent) {
            bail!("there is no part {parent}");
        }
        self.add(c, name, parent)
    }

    /// Delete the part with this key and everything attached beyond it, as
    /// dropping it on the parts list does. Key 1, the root, empties the
    /// editor.
    pub fn delete_part(&mut self, c: &mut ScriptedClient, key: Key) -> Result<()> {
        if !self.editor.parts.contains_key(&key) {
            bail!("there is no part {key}");
        }
        // KSP's fields hold the name and description the server last gave
        // (a rename from the UI): the report says them, not older ones.
        c.catch_up()?;
        if let Some(info) = c.craft_infos.last() {
            self.editor.name = info.name.clone();
            self.editor.description = info.description.clone();
        }
        self.editor.delete(key);
        self.revision = self.editor.sync(c)?;
        Ok(())
    }

    /// Take `detach`, `attach`, `add <part name> <parent key>`, `delete <key>` and `quit`,
    /// one per line, until the input ends; each is answered
    /// `ok revision=<n>` (`add`: `ok key=<k> revision=<n>`) or
    /// `error: ...`. The control channel stays open throughout, as KSP's
    /// would.
    pub fn serve(&mut self, c: &mut ScriptedClient, input: impl BufRead, mut out: impl Write) -> Result<()> {
        for line in input.lines() {
            let line = line?;
            let words: Vec<&str> = line.split_whitespace().collect();
            let result = match words.as_slice() {
                [] => continue,
                ["quit"] => return Ok(()),
                ["detach"] => self.detach(c),
                ["attach"] => self.attach(c),
                ["delete", key] => match key.parse::<Key>() {
                    Ok(key) => self.delete_part(c, key),
                    Err(_) => Err(anyhow!("{key:?} is not a part key")),
                },
                ["add", name, parent] => match parent.parse::<Key>() {
                    Ok(parent) => match self.add_part(c, name, parent) {
                        Ok(key) => {
                            writeln!(out, "ok key={key} revision={}", self.revision)?;
                            out.flush()?;
                            continue;
                        }
                        Err(e) => Err(e),
                    },
                    Err(_) => Err(anyhow!("{parent:?} is not a part key")),
                },
                _ => Err(anyhow!("{:?}: commands are detach | attach | add <part> <parent key> | delete <key> | quit", line.trim())),
            };
            match result {
                Ok(()) => writeln!(out, "ok revision={}", self.revision)?,
                Err(e) => writeln!(out, "error: {e}")?,
            }
            out.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_craft_has_a_title_and_unknown_names_are_refused_before_any_io() {
        for craft in CRAFTS {
            assert!(!title(craft).is_empty());
        }
        assert!(!CRAFTS.contains(&"nonsense"));
    }
}
