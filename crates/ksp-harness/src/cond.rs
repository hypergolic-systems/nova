//! Conditions over a JSON document, written `path op value`:
//! `scene==FLIGHT`, `vessel.altitude>100`, `flight_ready=true`,
//! `log.exceptions==0`. Used by `ksp-harness wait` and by scenarios.

use anyhow::{bail, Result};
use serde_json::Value;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
}

#[derive(Debug, Clone)]
pub struct Cond {
    pub path: String,
    pub op: Op,
    pub value: String,
}

impl fmt::Display for Cond {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let op = match self.op {
            Op::Eq => "==",
            Op::Ne => "!=",
            Op::Gt => ">",
            Op::Ge => ">=",
            Op::Lt => "<",
            Op::Le => "<=",
        };
        write!(f, "{}{}{}", self.path, op, self.value)
    }
}

impl std::str::FromStr for Cond {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        // Two-character operators first so `>=` is not read as `>`.
        const OPS: [(&str, Op); 7] = [
            ("==", Op::Eq),
            ("!=", Op::Ne),
            (">=", Op::Ge),
            ("<=", Op::Le),
            (">", Op::Gt),
            ("<", Op::Lt),
            ("=", Op::Eq),
        ];
        let found = OPS
            .iter()
            .filter_map(|(text, op)| s.find(text).map(|at| (at, *text, *op)))
            .min_by_key(|(at, text, _)| (*at, std::cmp::Reverse(text.len())));
        let Some((at, text, op)) = found else {
            bail!("condition '{s}' has no operator (expected e.g. scene==FLIGHT, vessel.altitude>100)");
        };
        let path = s[..at].trim();
        let value = s[at + text.len()..].trim();
        if path.is_empty() || value.is_empty() {
            bail!("condition '{s}' needs a path and a value");
        }
        Ok(Cond { path: path.to_string(), op, value: value.to_string() })
    }
}

/// Look up a dotted path (`vessel.altitude`, `entries.0.message`).
pub fn lookup<'a>(doc: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(doc, |v, key| match v {
        Value::Object(map) => map.get(key),
        Value::Array(items) => key.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    })
}

fn scalar_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

impl Cond {
    /// A missing path or a null value never satisfies a condition, except
    /// the explicit `path==null` / `path!=null`.
    pub fn holds(&self, doc: &Value) -> bool {
        let actual = lookup(doc, &self.path).unwrap_or(&Value::Null);
        if self.value == "null" {
            return match self.op {
                Op::Eq => actual.is_null(),
                Op::Ne => !actual.is_null(),
                _ => false,
            };
        }
        if actual.is_null() {
            return false;
        }
        if let (Some(a), Ok(b)) = (actual.as_f64(), self.value.parse::<f64>()) {
            return match self.op {
                Op::Eq => a == b,
                Op::Ne => a != b,
                Op::Gt => a > b,
                Op::Ge => a >= b,
                Op::Lt => a < b,
                Op::Le => a <= b,
            };
        }
        let a = scalar_text(actual);
        match self.op {
            Op::Eq => a == self.value,
            Op::Ne => a != self.value,
            Op::Gt => a > self.value,
            Op::Ge => a >= self.value,
            Op::Lt => a < self.value,
            Op::Le => a <= self.value,
        }
    }

    /// `path=actual`, for timeout messages.
    pub fn describe_actual(&self, doc: &Value) -> String {
        match lookup(doc, &self.path) {
            Some(v) => format!("{}={}", self.path, scalar_text(v)),
            None => format!("{}=<missing>", self.path),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn holds(cond: &str, doc: &Value) -> bool {
        cond.parse::<Cond>().unwrap().holds(doc)
    }

    #[test]
    fn compares_numbers_strings_and_bools() {
        let doc = json!({"scene": "FLIGHT", "flight_ready": true, "vessel": {"altitude": 78.5, "parts": 8}});
        assert!(holds("scene==FLIGHT", &doc));
        assert!(holds("scene=FLIGHT", &doc));
        assert!(holds("scene!=MAINMENU", &doc));
        assert!(holds("flight_ready==true", &doc));
        assert!(holds("vessel.altitude>78", &doc));
        assert!(holds("vessel.altitude>=78.5", &doc));
        assert!(!holds("vessel.altitude<78.5", &doc));
        assert!(holds("vessel.parts==8", &doc));
        assert!(holds("vessel.parts<=8", &doc));
    }

    #[test]
    fn missing_and_null_only_match_explicit_null() {
        let doc = json!({"vessel": null});
        assert!(!holds("vessel.altitude>0", &doc));
        assert!(!holds("vessel.altitude<0", &doc));
        assert!(!holds("vessel.name!=x", &doc));
        assert!(holds("vessel==null", &doc));
        assert!(!holds("vessel!=null", &doc));
        assert!(holds("nothing==null", &doc));
    }

    #[test]
    fn rejects_malformed() {
        assert!("scene".parse::<Cond>().is_err());
        assert!("==FLIGHT".parse::<Cond>().is_err());
    }
}
