//! A firing order: the stages of the editor's document
//! ([`crate::craft::CraftDoc::stages`]) and those of a vessel still to fire
//! ([`crate::world::Vessel::stages`]), and what the staging commands do to
//! one (`SetPartStage`, `MoveStage`, `AddStage`, `RemoveStage`;
//! specs/topic-protocol.md §5.4). One rule for the editor and for a flight
//! (specs/design/staging.md STAGE-41: the order can be changed in flight as
//! in the editor).
//!
//! Each operation checks everything before it changes anything: on an
//! error the order is as it was and no id was minted. What the parts are
//! (whether one exists, its title, whether it does anything when staged)
//! is the caller's to say.

use std::collections::BTreeSet;

use crate::craft::DocError;
use crate::world::PartId;

/// A stage's id: stable while the stage exists, never zero, never reused
/// within its document or vessel. Not its position.
pub type StageId = u32;

/// Most stages an order may hold.
pub const MAX_STAGES: usize = 1_000;

/// One stage of a firing order.
#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    pub id: StageId,
    /// In the order they were put there. In the editor's document, loose
    /// parts included: a held part keeps its place.
    pub parts: Vec<PartId>,
}

/// Where a staging command puts parts.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum StageTarget {
    Stage(StageId),
    /// A new stage at this position of the order as it is before the
    /// command.
    NewAt(usize),
    Unstaged,
}

/// A part as a staging command sees it.
pub struct Named<'a> {
    pub title: &'a str,
    /// It does something when its stage fires.
    pub stageable: bool,
}

/// A new id: `next`, which then moves on.
pub fn mint(next: &mut StageId) -> StageId {
    let id = (*next).max(1);
    *next = id.saturating_add(1);
    id
}

fn position(stages: &[Stage], stage: StageId) -> Result<usize, DocError> {
    stages.iter().position(|s| s.id == stage).ok_or(DocError::UnknownStage(stage))
}

fn beyond(at: usize, stages: &[Stage]) -> DocError {
    DocError::Invalid(format!("position {at} is beyond the {} stages there are", stages.len()))
}

/// Put `parts` in a stage, taking each out of the one it is in; a stage
/// emptied by that goes, unless it is where they are going. `part` says
/// what each part named is (`None`: not there). Returns the stage they
/// went to, `None` for [`StageTarget::Unstaged`].
pub fn set_stage<'a>(
    stages: &mut Vec<Stage>,
    next: &mut StageId,
    parts: &[PartId],
    target: StageTarget,
    part: impl Fn(PartId) -> Option<Named<'a>>,
) -> Result<Option<StageId>, DocError> {
    if parts.is_empty() {
        return Err(DocError::Invalid("no parts named".to_string()));
    }
    let mut seen = BTreeSet::new();
    for id in parts {
        let named = part(*id).ok_or(DocError::UnknownPart(*id))?;
        if !named.stageable {
            return Err(DocError::Refused(format!("{} does nothing when staged", named.title)));
        }
        if !seen.insert(*id) {
            return Err(DocError::Invalid(format!("{} is named twice", named.title)));
        }
    }
    match target {
        StageTarget::Stage(stage) => {
            position(stages, stage)?;
        }
        StageTarget::NewAt(at) if at > stages.len() => return Err(beyond(at, stages)),
        StageTarget::NewAt(_) if stages.len() >= MAX_STAGES => {
            return Err(DocError::Refused(format!("a craft may have {MAX_STAGES} stages")));
        }
        _ => {}
    }
    let target_id = match target {
        StageTarget::Stage(stage) => Some(stage),
        StageTarget::NewAt(at) => {
            let stage = mint(next);
            stages.insert(at, Stage { id: stage, parts: Vec::new() });
            Some(stage)
        }
        StageTarget::Unstaged => None,
    };
    stages.retain_mut(|s| {
        let before = s.parts.len();
        s.parts.retain(|id| !seen.contains(id));
        before == 0 || !s.parts.is_empty() || Some(s.id) == target_id
    });
    if let Some(stage) = target_id.and_then(|id| stages.iter_mut().find(|s| s.id == id)) {
        stage.parts.extend_from_slice(parts);
    }
    Ok(target_id)
}

/// Move a stage to position `to` of the order. Returns whether anything
/// moved.
pub fn move_stage(stages: &mut Vec<Stage>, stage: StageId, to: usize) -> Result<bool, DocError> {
    let from = position(stages, stage)?;
    if to >= stages.len() {
        return Err(beyond(to, stages));
    }
    if from == to {
        return Ok(false);
    }
    let s = stages.remove(from);
    stages.insert(to, s);
    Ok(true)
}

/// Insert an empty stage at position `at`.
pub fn add_stage(stages: &mut Vec<Stage>, next: &mut StageId, at: usize) -> Result<StageId, DocError> {
    if at > stages.len() {
        return Err(beyond(at, stages));
    }
    if stages.len() >= MAX_STAGES {
        return Err(DocError::Refused(format!("a craft may have {MAX_STAGES} stages")));
    }
    let id = mint(next);
    stages.insert(at, Stage { id, parts: Vec::new() });
    Ok(id)
}

/// Remove an empty stage. A stage that holds parts is refused with what
/// `held` says of them.
pub fn remove_stage(stages: &mut Vec<Stage>, stage: StageId, held: impl FnOnce(&[PartId]) -> String) -> Result<(), DocError> {
    let at = position(stages, stage)?;
    if !stages[at].parts.is_empty() {
        return Err(DocError::Refused(held(&stages[at].parts)));
    }
    stages.remove(at);
    Ok(())
}

/// "N parts" for a refusal.
pub fn count(n: usize) -> String {
    format!("{n} part{}", if n == 1 { "" } else { "s" })
}

/// "it" or "them", for `n` things.
pub fn them(n: usize) -> &'static str {
    if n == 1 {
        "it"
    } else {
        "them"
    }
}
