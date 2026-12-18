//! The flight session the UI's power tests use (`--flight power`), against
//! a real `nova-server` on the shipped definitions: every state those tests
//! need is reached, in the order they reach it, by the commands a UI sends.
//!
//! Needs `target/debug/nova-server` (`cargo build -p nova-server`); skipped
//! without it.

use std::path::PathBuf;

use nova_proto::topics as tp;
use nova_scripted_client::flight_session;
use nova_scripted_client::{ScriptedClient, ServerProcess, TopicProbe};

fn server_bin() -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/nova-server");
    p.exists().then_some(p)
}

#[test]
fn the_power_craft_reaches_every_state_the_power_view_is_tested_in() {
    let Some(bin) = server_bin() else {
        eprintln!("skipped: no target/debug/nova-server");
        return;
    };
    let data = std::env::temp_dir().join(format!("nova-flight-session-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let definitions = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data");
    // Stock's titles come from the PART configs of a GameData directory.
    let gamedata = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/power/GameData");
    let server = ServerProcess::spawn(
        &bin,
        &["--lockstep", "--dev-commands", "--data-dir", data.to_str().unwrap(), "--gamedata", gamedata.to_str().unwrap(), "--definitions", definitions.to_str().unwrap()],
    )
    .unwrap();
    let a = server.announcement.clone();
    let mut c = ScriptedClient::connect_lockstep(&a.control, &a.token).unwrap();
    let mut s = flight_session::open(&mut c, &a.token, "power").unwrap();
    let id = |name: &str| s.parts.iter().find(|(n, _)| n == name).unwrap().1;
    let (okto, spw, ox4) = (id("probeCoreOcto.v2"), id("solarPanels1"), id("solarPanels4"));
    let mut ui = TopicProbe::connect(&a.topics, &a.token).unwrap();
    ui.subscribe(tp::TopicKind::VesselPower, s.vessel).unwrap();
    ui.subscribe(tp::TopicKind::VesselStructure, s.vessel).unwrap();
    ui.sync().unwrap();
    let title = |id: u32| ui.structures[&s.vessel].parts.iter().find(|p| p.id == id).unwrap().title.clone();
    assert_eq!(title(okto), "Probodobodyne OKTO");
    assert_eq!(title(ox4), "OX-4L 1x6 Photovoltaic Panels");
    let vessel = s.vessel;
    let panel = |ui: &TopicProbe, part: u32| ui.power[&vessel][&part].devices[0].clone();

    // The pad starts in the night.
    s.until(&mut c, &["sun"], 30_000.0).unwrap();
    eprintln!("sun at ut {:.0} bus {:.3}", c.ut, s.bus(c.ut));
    ui.sync().unwrap();
    assert_eq!(panel(&ui, spw).deploy.unwrap().state, tp::DeployState::Folded as i32);

    // Extend both: the SP-W is out 4 s later, the OX-4L 6 s.
    let (r, _) = ui.command(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: vec![spw, ox4], extended: true })).unwrap();
    assert_eq!(r.status, tp::CommandStatus::Ok as i32);
    assert_eq!(panel(&ui, spw).deploy.unwrap().state, tp::DeployState::Extending as i32);
    s.run(&mut c, 4.5).unwrap();
    ui.sync().unwrap();
    assert_eq!(panel(&ui, spw).deploy.unwrap().state, tp::DeployState::Extended as i32);
    assert_eq!(panel(&ui, ox4).deploy.unwrap().state, tp::DeployState::Extending as i32);
    s.run(&mut c, 2.0).unwrap();
    ui.sync().unwrap();
    assert_eq!(panel(&ui, ox4).deploy.unwrap().state, tp::DeployState::Extended as i32);
    assert!(panel(&ui, spw).available_power > 0.0);

    // The OX-4L does not retract; the SP-W does, in 4 s.
    let (r, _) = ui.command(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: vec![ox4], extended: false })).unwrap();
    assert_eq!(r.status, tp::CommandStatus::Refused as i32);
    assert_eq!(r.message, "OX-4L 1x6 Photovoltaic Panels cannot be retracted once extended");
    ui.command(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: vec![spw], extended: false })).unwrap();
    assert_eq!(panel(&ui, spw).deploy.unwrap().state, tp::DeployState::Retracting as i32);
    s.run(&mut c, 4.5).unwrap();
    ui.sync().unwrap();
    assert_eq!(panel(&ui, spw).deploy.unwrap().state, tp::DeployState::Folded as i32);

    // The test load drains the batteries at their 350 W: caution below
    // 30 %, the cell on below 20 %, carrying the load and charging them.
    ui.command(tp::command::Op::SetTestLoad(tp::SetTestLoad { part: okto, on: true })).unwrap();
    s.until(&mut c, &["bus-below", "0.3"], 10_000.0).unwrap();
    eprintln!("caution at ut {:.0} bus {:.3}", c.ut, s.bus(c.ut));
    assert!(s.bus(c.ut) < 0.3 && s.bus(c.ut) > 0.2, "{}", s.bus(c.ut));
    s.until(&mut c, &["cell-on"], 10_000.0).unwrap();
    eprintln!("cell on at ut {:.0} bus {:.3}", c.ut, s.bus(c.ut));
    assert!(s.bus(c.ut) < 0.2 + 0.01, "{}", s.bus(c.ut));
    // With the load off the cell charges them, and stops above 80 %.
    ui.command(tp::command::Op::SetTestLoad(tp::SetTestLoad { part: okto, on: false })).unwrap();
    s.until(&mut c, &["cell-off"], 20_000.0).unwrap();
    eprintln!("cell off at ut {:.0} bus {:.3}", c.ut, s.bus(c.ut));
    assert!(s.bus(c.ut) > 0.8 - 0.01, "{}", s.bus(c.ut));

    // The load again, kept on: the cell starts again and runs its store of
    // reactants dry (it has no tank), and the batteries fall below 10 %.
    ui.command(tp::command::Op::SetTestLoad(tp::SetTestLoad { part: okto, on: true })).unwrap();
    s.until(&mut c, &["cell-dry"], 40_000.0).unwrap();
    eprintln!("cell dry at ut {:.0} bus {:.3}", c.ut, s.bus(c.ut));
    s.until(&mut c, &["bus-below", "0.1"], 20_000.0).unwrap();
    eprintln!("alert at ut {:.0}", c.ut);
    drop(server);
    let _ = std::fs::remove_dir_all(&data);
}
