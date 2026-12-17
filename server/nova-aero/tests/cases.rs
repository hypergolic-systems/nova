//! The shared cases the C# evaluator is checked against (Decision 15):
//! `tests/cases.txt` is what `nova_aero::cases::write` gives now.

use std::path::PathBuf;

fn path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/cases.txt")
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
    assert!(
        checked_in == now,
        "tests/cases.txt is stale: regenerate it with \
         `NOVA_AERO_WRITE_CASES=1 cargo test -p nova-aero --test cases`"
    );
    // A header the checker recognises the file by, then about sixty
    // cases, every one with a name and its forces.
    let mut lines = now.lines();
    let header = lines.next().unwrap_or_default();
    assert!(
        header.starts_with(nova_aero::cases::HEADER),
        "the first line is {header:?}"
    );
    let cases: Vec<&str> = lines.collect();
    assert!((50..=90).contains(&cases.len()), "{} cases", cases.len());
    assert!(cases
        .iter()
        .all(|l| l.starts_with("case ") && l.matches(" | ").count() == 3));
}
