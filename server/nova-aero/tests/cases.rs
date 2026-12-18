//! The shared cases the C# evaluator is checked against (Decision 15):
//! `tests/cases.txt` is what `nova_aero::cases::write` gives now.
//!
//! The file is compared number by number within 1e-12 of the larger
//! (some thousands of units in the last place), not as text: its forces go
//! through the platform's `powf`, `asin` and `atan`, whose last bit may
//! differ between C libraries (the file is written on Linux; macOS's libm
//! may round otherwise).

use std::path::PathBuf;

fn path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/cases.txt")
}

/// Two numbers of the file agree when they differ by no more than this
/// share of the larger: relative only, with no absolute floor, so a number
/// near zero must match as closely as its own magnitude.
const RELATIVE_TOLERANCE: f64 = 1e-12;

fn same_number(a: f64, b: f64) -> bool {
    if a == b {
        return true;
    }
    let scale = a.abs().max(b.abs()).max(1e-300);
    (a - b).abs() <= RELATIVE_TOLERANCE * scale
}

/// Whether two lines of the file say the same: the same words in the same
/// places, and numbers that agree within [`RELATIVE_TOLERANCE`].
fn same_line(a: &str, b: &str) -> bool {
    let (wa, wb): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    wa.len() == wb.len()
        && wa.iter().zip(&wb).all(|(x, y)| {
            x == y
                || matches!(
                    (x.parse::<f64>(), y.parse::<f64>()),
                    (Ok(p), Ok(q)) if same_number(p, q)
                )
        })
}

/// Regenerate with
/// `NOVA_AERO_WRITE_CASES=1 cargo test -p nova-aero --test cases`.
#[test]
fn the_checked_in_cases_are_current() {
    let now = nova_aero::cases::write();
    if std::env::var_os("NOVA_AERO_WRITE_CASES").is_some() {
        std::fs::write(path(), &now).expect("tests/cases.txt is writable");
        return;
    }
    let checked_in = std::fs::read_to_string(path()).unwrap_or_default();
    let stale = "tests/cases.txt is stale: regenerate it with \
                 `NOVA_AERO_WRITE_CASES=1 cargo test -p nova-aero --test cases`";
    let (old, new): (Vec<&str>, Vec<&str>) = (checked_in.lines().collect(), now.lines().collect());
    assert_eq!(old.len(), new.len(), "{stale}");
    for (o, n) in old.iter().zip(&new) {
        assert!(same_line(o, n), "{stale}\n  file: {o}\n  now:  {n}");
    }
    // A header the checker recognises the file by, then one line for every
    // case the generator defines, in its order, each with a name and its
    // forces.
    let mut lines = now.lines();
    let header = lines.next().unwrap_or_default();
    assert!(
        header.starts_with(nova_aero::cases::HEADER),
        "the first line is {header:?}"
    );
    let lines: Vec<&str> = lines.collect();
    let defined = nova_aero::cases::cases();
    assert!(!defined.is_empty());
    assert_eq!(lines.len(), defined.len());
    for (line, case) in lines.iter().zip(&defined) {
        assert!(
            line.starts_with(&format!("case {} ", case.name)),
            "{line:.60} is not case {}",
            case.name
        );
        assert_eq!(line.matches(" | ").count(), 3, "{line:.60}");
    }
}

/// The comparison tolerates the last bits a C library may round
/// differently, and nothing a change to the evaluator would make.
#[test]
fn the_comparison_tolerates_rounding_and_nothing_more() {
    assert!(same_line("case a 1.0 | 0.30000000000000004", "case a 1.0 | 0.3"));
    assert!(!same_line("case a 1.0 | 0.3", "case a 1.0 | 0.3001"));
    assert!(!same_line("case a 1.0", "case b 1.0"));
    assert!(!same_line("case a 1.0", "case a 1.0 2.0"));
}
