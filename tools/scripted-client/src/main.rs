//! `nova-scripted-client`: drive a running `nova-server` through the control
//! channel with the demonstration flight, in real time, so the browser UI
//! has something to show.
//!
//! ```text
//! nova-server --dev &
//! nova-scripted-client --control 127.0.0.1:47600
//! ```

use anyhow::{Context, Result};
use clap::Parser;
use nova_scripted_client::{scenario, ScriptedClient};

#[derive(Parser, Debug)]
#[command(name = "nova-scripted-client", about = "Fly a scripted flight against nova-server")]
struct Args {
    /// The server's control address.
    #[arg(long, default_value = "127.0.0.1:47600")]
    control: String,
    /// The server's token (not needed with `nova-server --dev`).
    #[arg(long, default_value = "")]
    token: String,
    /// Read the address and token from a file written by
    /// `nova-server --announce-file`.
    #[arg(long)]
    announce_file: Option<std::path::PathBuf>,
    /// Seconds of UT per second of real time. 0: as fast as possible
    /// (`--lockstep` only).
    #[arg(long, default_value_t = 1.0)]
    speed: f64,
    /// Number of flights before exiting. 0: loop for ever.
    #[arg(long, default_value_t = 0)]
    passes: u32,
    /// Length of the upper-stage burn, seconds of UT.
    #[arg(long, default_value_t = 25.0)]
    upper_burn: f64,
    /// Length of the final coast, seconds of UT.
    #[arg(long, default_value_t = 30.0)]
    coast: f64,
    /// DEVELOPMENT ONLY: before the flight, put this many satellites straight
    /// into assorted orbits about Kerbin and one about the Mun, with the
    /// server's placement command (it must run with --dev or
    /// --dev-commands), so that a fleet UI has vessels on rails to show.
    #[arg(long, default_value_t = 0)]
    fleet: u32,
    /// Listen here for `pause`, `resume` and `warp <n>`, one per line
    /// (for example `echo "warp 10" | nc 127.0.0.1 47602`).
    #[arg(long)]
    commands: Option<String>,
    /// Instead of flying: enter the editor, build this craft there part by
    /// part (empty, probe, satellite, two-stage, boosters, undefined-part,
    /// large, workshop) and hold the session open for a staging UI. Takes
    /// `detach`, `attach`, `add <part> <parent key>` and `quit` as lines on
    /// standard input; with
    /// `--editor-hold`, ignores standard input and holds until killed.
    #[arg(long)]
    editor: Option<String>,
    #[arg(long)]
    editor_hold: bool,
    /// Instead of flying the demonstration: build this craft (power) of
    /// Nova's stock parts in the editor, launch it to the pad and hold it
    /// there, moving time on only when asked: `run <seconds>`,
    /// `until <condition> [<max seconds>]`, `state` and `quit` as lines on
    /// standard input. The server must run on the shipped definitions, with
    /// the craft's PART configs for stock's titles (`--gamedata
    /// tools/scripted-client/fixtures/power/GameData --definitions data`).
    #[arg(long)]
    flight: Option<String>,
    /// The server runs with `--lockstep`: the client moves its clock, at
    /// `--speed` (0: as fast as the server goes). Without it the server's
    /// clock runs by itself, `--speed` is its warp (physics warp at most),
    /// and pause and warp are the server's commands.
    #[arg(long)]
    lockstep: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let (control, token) = match &args.announce_file {
        Some(path) => {
            let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            let a = nova_scripted_client::server::Announcement::parse(text.trim())?;
            (a.control, a.token)
        }
        None => (args.control.clone(), args.token.clone()),
    };
    let mut client = if args.lockstep { ScriptedClient::connect_lockstep(&control, &token)? } else { ScriptedClient::connect(&control, &token)? };
    eprintln!("connected to nova-server {} at {control}; topics at {}", client.welcome.build, client.welcome.topics_url);
    if let Some(craft) = &args.editor {
        let mut session = nova_scripted_client::editor_session::open(&mut client, craft)?;
        // One line a test can wait for: the document is complete.
        println!("editor craft={craft} parts={} revision={}", session.editor.parts.len(), session.revision);
        if args.editor_hold {
            loop {
                std::thread::park();
            }
        }
        return session.serve(&mut client, std::io::stdin().lock(), std::io::stdout());
    }
    if let Some(craft) = &args.flight {
        let mut session = nova_scripted_client::flight_session::open(&mut client, &token, craft)?;
        // One line a test can wait for: the vessel and its parts' ids.
        println!("{}", session.announce());
        return session.serve(&mut client, std::io::stdin().lock(), std::io::stdout());
    }
    let remote = match args.commands.as_deref().map(scenario::Remote::listen).transpose()? {
        Some((addr, rx)) => {
            eprintln!("commands (pause | resume | warp <n>) on {addr}");
            Some(rx)
        }
        None => None,
    };
    scenario::demo(&mut client, args.speed, args.passes, args.upper_burn, args.coast, remote, args.fleet)
}
