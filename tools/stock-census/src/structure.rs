//! A part's strength as KSP has it: the `[structure]` table of a definition
//! (`server/nova-server/src/defs.rs`, specs/architecture.md D34), from the
//! part's `PART` config.
//!
//! KSP sets a part's fields from its `PART` node's values in order, by
//! reflection (`PartLoader.ApplyPartValue`), so where a key is written twice
//! the last wins, and where a config does not write a key the part keeps
//! the field's initial value in `Part` (Assembly-CSharp `Part.cs`):
//! `breakingForce = 22`, `breakingTorque = 22`, `crashTolerance = 9`.

use std::fmt::Write as _;

/// The three keys: the config's name, the definition's, and the initial
/// value of `Part`'s field (kN, kN·m as KSP reads them; m/s).
pub const KEYS: [(&str, &str, f64); 3] =
    [("breakingForce", "breaking_force_kn", 22.0), ("breakingTorque", "breaking_torque_knm", 22.0), ("crashTolerance", "crash_tolerance_m_s", 9.0)];

/// One key's value for a part: the definition's key, the value, and
/// whether it is KSP's default because the config gives none.
pub struct Value {
    pub key: &'static str,
    pub value: f64,
    pub defaulted: bool,
}

/// The three values KSP uses for the part this `PART` node configures. An
/// error names a key whose value is not a number (KSP would throw).
pub fn values(part: &ksp_cfg::Node) -> Result<Vec<Value>, String> {
    KEYS.iter()
        .map(|&(cfg_key, key, default)| match part.get_all(cfg_key).last() {
            Some(text) => ksp_cfg::number(text).map(|value| Value { key, value, defaulted: false }).ok_or_else(|| format!("{cfg_key} = {text:?} is not a number")),
            None => Ok(Value { key, value: default, defaulted: true }),
        })
        .collect()
}

/// The `[structure]` table's lines, a default marked as one.
pub fn table(values: &[Value]) -> String {
    let mut s = String::from("[structure]\n");
    for v in values {
        if v.defaulted {
            let _ = writeln!(s, "{} = {}   # KSP's default: the config gives none", v.key, v.value);
        } else {
            let _ = writeln!(s, "{} = {}", v.key, v.value);
        }
    }
    s
}
