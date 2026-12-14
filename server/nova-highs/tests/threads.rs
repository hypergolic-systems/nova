//! A `Highs` handle may cross threads (`unsafe impl Send`): what that
//! promises, exercised under real concurrency.
//!
//! Invariants:
//! - a handle gives the same answers, bit for bit, whichever threads create
//!   it, solve it, re-solve it warm and drop it;
//! - many handles in use at once on many threads do not disturb each other;
//! - a thread can solve handles after other handles were dropped on it
//!   (dropping one resets that thread's HiGHS scheduler).

use std::sync::mpsc;
use std::thread;

use nova_highs::{ColIdx, Highs, RowIdx, Sense, INFINITY};

/// A small random-looking LP that is always feasible and bounded:
/// maximise c·x over 0 ≤ x ≤ u with a few covering rows.
struct Lp {
    h: Highs,
    cols: Vec<ColIdx>,
    rows: Vec<RowIdx>,
    seed: u64,
}

fn next(state: &mut u64) -> f64 {
    // splitmix64
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

fn build(seed: u64) -> Lp {
    let mut s = seed;
    let mut h = Highs::new();
    let n = 12 + (seed % 9) as usize;
    let cols: Vec<ColIdx> = (0..n).map(|_| h.add_column(0.5 + next(&mut s), 0.0, 1.0 + 9.0 * next(&mut s))).collect();
    let mut rows = Vec::new();
    for _ in 0..n / 2 {
        let coeffs: Vec<(ColIdx, f64)> = cols.iter().filter_map(|c| (next(&mut s) < 0.4).then(|| (*c, 0.2 + next(&mut s)))).collect();
        rows.push(h.add_row(-INFINITY, 3.0 + 10.0 * next(&mut s), &coeffs));
    }
    h.set_sense(Sense::Maximize);
    Lp { h, cols, rows, seed }
}

/// One solve; then `rounds` warm re-solves, each after a change that depends
/// only on the seed and the round. Returns every solution, as bits.
fn work(lp: &mut Lp, from: usize, rounds: usize) -> Vec<Vec<u64>> {
    let mut out = Vec::new();
    for round in from..from + rounds {
        let mut s = lp.seed ^ (round as u64).wrapping_mul(0xD1B5_4A32_D192_ED03);
        let c = lp.cols[(next(&mut s) * lp.cols.len() as f64) as usize % lp.cols.len()];
        lp.h.set_col_cost(c, 0.1 + 2.0 * next(&mut s));
        let r = lp.rows[(next(&mut s) * lp.rows.len() as f64) as usize % lp.rows.len()];
        lp.h.set_row_bounds(r, -INFINITY, 2.0 + 12.0 * next(&mut s));
        let x = lp.h.solve().expect("feasible and bounded");
        out.push(x.iter().map(|v| v.to_bits()).collect());
        out.push(vec![lp.h.objective_value().to_bits(), lp.h.last_simplex_iterations().unwrap_or(-1) as u64]);
    }
    out
}

const LPS: u64 = 96;
const ROUNDS: usize = 40;

fn on_one_thread() -> Vec<Vec<Vec<u64>>> {
    (0..LPS)
        .map(|seed| {
            let mut lp = build(seed);
            let mut all = work(&mut lp, 0, ROUNDS / 2);
            all.extend(work(&mut lp, ROUNDS / 2, ROUNDS / 2));
            all
        })
        .collect()
}

#[test]
fn a_handle_is_send_and_not_sync() {
    fn send<T: Send>() {}
    send::<Highs>();
    // Not `Sync`: there is no stable negative bound to assert it with; the
    // raw pointer field withholds it and nothing adds it back.
}

#[test]
fn handles_built_on_one_thread_solved_on_others_and_dropped_on_a_third_give_the_same_bits() {
    let expected = on_one_thread();

    // Built here; first half of the work on one set of threads, all at
    // once; second half (warm, from the basis the first left) on another
    // set; dropped on a third.
    let lps: Vec<Lp> = (0..LPS).map(build).collect();
    let threads = 16;
    let mut first: Vec<Vec<(u64, Lp)>> = (0..threads).map(|_| Vec::new()).collect();
    for lp in lps {
        let slot = (lp.seed as usize) % threads;
        first[slot].push((lp.seed, lp));
    }
    let (tx, rx) = mpsc::channel();
    let handles: Vec<_> = first
        .into_iter()
        .map(|batch| {
            let tx = tx.clone();
            thread::spawn(move || {
                for (seed, mut lp) in batch {
                    let got = work(&mut lp, 0, ROUNDS / 2);
                    tx.send((seed, lp, got)).unwrap();
                }
            })
        })
        .collect();
    drop(tx);
    let mut halfway: Vec<(u64, Lp, Vec<Vec<u64>>)> = rx.iter().collect();
    for h in handles {
        h.join().unwrap();
    }
    halfway.sort_by_key(|(seed, ..)| *seed);
    assert_eq!(halfway.len(), LPS as usize);

    // A different distribution for the second half, so that handles that
    // shared a thread no longer do.
    let mut second: Vec<Vec<(u64, Lp, Vec<Vec<u64>>)>> = (0..threads).map(|_| Vec::new()).collect();
    for (seed, lp, got) in halfway {
        second[(seed as usize / 3 + 5) % threads].push((seed, lp, got));
    }
    let (tx, rx) = mpsc::channel();
    let (to_drop, dropped) = mpsc::channel::<Lp>();
    let dropper = thread::spawn(move || dropped.iter().count());
    let handles: Vec<_> = second
        .into_iter()
        .map(|batch| {
            let tx = tx.clone();
            let to_drop = to_drop.clone();
            thread::spawn(move || {
                for (seed, mut lp, mut got) in batch {
                    got.extend(work(&mut lp, ROUNDS / 2, ROUNDS / 2));
                    tx.send((seed, got)).unwrap();
                    to_drop.send(lp).unwrap();
                }
            })
        })
        .collect();
    drop(tx);
    drop(to_drop);
    let mut done: Vec<(u64, Vec<Vec<u64>>)> = rx.iter().collect();
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(dropper.join().unwrap(), LPS as usize);
    done.sort_by_key(|(seed, _)| *seed);
    for (seed, got) in done {
        assert_eq!(got, expected[seed as usize], "LP {seed}");
    }
}

#[test]
fn a_thread_goes_on_solving_after_handles_are_dropped_on_it_while_others_solve() {
    // Dropping a handle resets the calling thread's HiGHS scheduler. Each
    // thread here interleaves building, solving and dropping, with live
    // handles across every drop, while the other threads do the same.
    let expected = on_one_thread();
    let threads = 24;
    let handles: Vec<_> = (0..threads)
        .map(|t| {
            thread::spawn(move || {
                let mut results = Vec::new();
                for pass in 0..4u64 {
                    let seed = (t as u64 * 4 + pass) % LPS;
                    let mut kept = build(seed);
                    let mut got = work(&mut kept, 0, ROUNDS / 2);
                    {
                        let mut other = build(seed + 1000);
                        work(&mut other, 0, 3);
                        // `other` is dropped here, with `kept` still live.
                    }
                    got.extend(work(&mut kept, ROUNDS / 2, ROUNDS / 2));
                    results.push((seed, got));
                }
                results
            })
        })
        .collect();
    for h in handles {
        for (seed, got) in h.join().unwrap() {
            assert_eq!(got, expected[seed as usize], "LP {seed}");
        }
    }
}
