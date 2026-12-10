//! Realistic shapes: a staged rocket, a large station, vessels coupled by
//! comms. Each is solved by the oracle and checked against every invariant of
//! spec §8 (1 to 11) and the R5 checks, then against properties specific
//! to the shape.

mod common;
use common::{assert_clean, solve_checked};
use nova_solver::verify;
use nova_solver::{gen, Problem, ResourceId, Role, Solution};

fn resource(problem: &Problem, name: &str) -> ResourceId {
    ResourceId(problem.resources.iter().position(|r| r.name == name).unwrap())
}

/// Production minus consumption of one resource by processes alone.
fn process_net(problem: &Problem, s: &Solution, r: ResourceId) -> f64 {
    let mut net = 0.0;
    for (i, p) in problem.processes.iter().enumerate() {
        for (node, rate) in p.net_by_node() {
            if problem.resource_of_node(node) == r {
                net += rate * s.activity[i];
            }
        }
    }
    net
}

#[test]
fn staged_rockets_of_several_sizes() {
    for (parts, seed) in [(30, 1), (50, 2), (50, 3), (120, 4), (300, 5), (300, 6)] {
        let problem = gen::staged_rocket(parts, seed);
        let s = solve_checked(&problem);
        // Shape-specific: engines with zero throttle neither run nor draw,
        // and no tank is ever refilled (nothing produces propellant).
        for (i, p) in problem.processes.iter().enumerate() {
            if p.demand == 0.0 {
                assert_eq!(s.activity[i], 0.0, "{} has zero demand", p.name);
            }
        }
        for name in ["LiquidFuel", "Oxidizer"] {
            let r = resource(&problem, name);
            for (i, st) in problem.stores.iter().enumerate() {
                if problem.resource_of_node(st.node) == r {
                    assert!(s.charge[i] <= 1e-9, "{} is being refilled", st.name);
                }
            }
        }
    }
}

#[test]
fn station_of_a_thousand_parts_in_sun_and_in_eclipse() {
    for (sunlight, seed) in [(1.0, 11), (0.0, 12), (0.15, 13)] {
        let problem = gen::station(1000, sunlight, seed);
        assert!(problem.processes.len() >= 300, "{} processes", problem.processes.len());
        assert!(problem.stores.len() >= 400, "{} stores", problem.stores.len());
        assert!(problem.resources.len() >= 10);
        let s = solve_checked(&problem);

        // Heat has no store: what is made is exactly what is rejected.
        let heat = resource(&problem, "Heat");
        assert!(process_net(&problem, &s, heat).abs() < 1e-6);

        // The crew (class 0) is never short while lower classes run: if any
        // crew member is below demand, no later load class that competes for
        // its inputs is holding it back (that is invariant 5), and all crew
        // are equally satisfied (identical processes, invariant 9).
        let crew: Vec<f64> = problem
            .processes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.name.starts_with("crew"))
            .map(|(i, _)| s.activity[i])
            .collect();
        for a in &crew {
            assert!((a - crew[0]).abs() < 1e-6);
        }

        if sunlight == 0.0 {
            // Nothing produces charge for free in eclipse except RTGs and fuel
            // cells, so the batteries are not being charged on net.
            let ec = resource(&problem, "ElectricCharge");
            let (mut out, mut inn) = (0.0, 0.0);
            for (i, st) in problem.stores.iter().enumerate() {
                if problem.resource_of_node(st.node) == ec {
                    out += s.discharge[i];
                    inn += s.charge[i];
                }
            }
            assert!(inn < 1e-6 || out < 1e-6, "batteries both charge ({inn}) and discharge ({out})");
        }
    }
}

#[test]
fn smaller_stations() {
    for (parts, sunlight, seed) in [(100, 0.5, 21), (300, 0.0, 22), (300, 1.0, 23)] {
        let problem = gen::station(parts, sunlight, seed);
        solve_checked(&problem);
    }
}

#[test]
fn vessels_coupled_by_comms() {
    for (vessels, seed) in [(2, 31), (5, 32), (12, 33), (30, 34)] {
        let problem = gen::comms_network(vessels, seed);
        let s = solve_checked(&problem);
        // A transmission's satisfaction is one number shared by every hop:
        // each vessel on its path gives it the same fraction of what it asks.
        // (True by construction of the model; what is checked here is that
        // no link carries more than its capacity, in the caller's own terms.)
        for l in &problem.limits {
            let used: f64 = l.terms.iter().map(|&(p, c)| c * s.activity[p.0]).sum();
            assert!(used <= l.max * (1.0 + 1e-6) + 1e-9, "{} carries {used} of {}", l.name, l.max);
        }
        // Avionics (class 0) on a vessel are never below transmissions
        // (class 1) that draw on the same bus.
        for (i, p) in problem.processes.iter().enumerate() {
            if p.role == (Role::Load { class: 0 }) && s.satisfaction(&problem, nova_solver::ProcessId(i)) < 1.0 - 1e-6 {
                let bus = p.inputs[0].node;
                for (j, q) in problem.processes.iter().enumerate() {
                    if q.role == (Role::Load { class: 1 }) && q.inputs.iter().any(|port| port.node == bus) {
                        assert!(s.activity[j] < 1e-6, "{} runs while {} is short", q.name, p.name);
                    }
                }
            }
        }
    }
}

/// Independent vessels solved together give what they give solved apart
/// (spec §5, last sentence).
#[test]
fn independent_vessels_can_be_solved_independently() {
    let a = gen::staged_rocket(40, 41);
    let b = gen::station(120, 0.3, 42);
    // Concatenate the two problems.
    let mut both = a.clone();
    let (r0, n0, p0) = (a.resources.len(), a.nodes.len(), a.processes.len());
    both.resources.extend(b.resources.iter().cloned());
    for mut n in b.nodes.iter().cloned() {
        n.resource.0 += r0;
        both.nodes.push(n);
    }
    for mut e in b.edges.iter().cloned() {
        e.from.0 += n0;
        e.to.0 += n0;
        both.edges.push(e);
    }
    for mut s in b.stores.iter().cloned() {
        s.node.0 += n0;
        both.stores.push(s);
    }
    for mut p in b.processes.iter().cloned() {
        for port in p.inputs.iter_mut().chain(p.outputs.iter_mut()) {
            port.node.0 += n0;
        }
        both.processes.push(p);
    }
    let sa = nova_solver::solve(&a).unwrap();
    let sb = nova_solver::solve(&b).unwrap();
    let s = nova_solver::solve(&both).unwrap();
    assert_clean(&verify::check_static(&both, &s), &both, &s);
    for i in 0..p0 {
        assert!((s.activity[i] - sa.activity[i]).abs() < 1e-6 * a.processes[i].demand.max(1.0));
    }
    for i in 0..b.processes.len() {
        assert!((s.activity[p0 + i] - sb.activity[i]).abs() < 1e-6 * b.processes[i].demand.max(1.0));
    }
    let scale = both.flow_scales();
    for (i, st) in both.stores.iter().enumerate() {
        let sc = scale[both.resource_of_node(st.node).0];
        let (d, c) = if i < a.stores.len() {
            (sa.discharge[i], sa.charge[i])
        } else {
            (sb.discharge[i - a.stores.len()], sb.charge[i - a.stores.len()])
        };
        assert!((s.discharge[i] - d).abs() < 1e-5 * sc && (s.charge[i] - c).abs() < 1e-5 * sc, "{}", st.name);
    }
}
