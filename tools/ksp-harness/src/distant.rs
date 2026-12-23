//! A nova-server at the far end of a network: started by the harness from
//! the install under test, with both of KSP's channels to it delayed
//! (`just scenario flight --rtt-ms 80`), as a player whose KSP is on another
//! machine has it. KSP attaches to it (plugins/Nova.Client/Attach.cs)
//! instead of starting its own. It keeps its saves and its log where KSP's
//! own server would.

use anyhow::{bail, Context, Result};
use nova_scripted_client::netem::{Link, Profile};
use nova_scripted_client::server::ServerProcess;
use std::net::{SocketAddr, UdpSocket};
use std::path::Path;

pub struct DistantServer {
    link: Link,
    server: ServerProcess,
}

impl DistantServer {
    /// Start `ksp_dir`'s server, `rtt` seconds away; `env` is what KSP gets.
    pub fn start(ksp_dir: &Path, rtt: f64, env: &[(String, String)]) -> Result<DistantServer> {
        if !(rtt >= 0.0 && rtt.is_finite()) {
            bail!("a round trip of {rtt} s is not one");
        }
        let ksp_dir = ksp_dir.canonicalize().with_context(|| format!("KSP directory {}", ksp_dir.display()))?;
        let gamedata = ksp_dir.join("GameData");
        let set = |name: &str| env.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        let bin = set("NOVA_SERVER_BIN").map_or_else(|| gamedata.join("Nova/bin/nova-server"), Into::into);
        let data = set("NOVA_DATA_DIR").unwrap_or_else(|| ksp_dir.join("NovaData").display().to_string());
        let definitions = set("NOVA_DEFINITIONS").unwrap_or_else(|| gamedata.join("Nova/Data").display().to_string());
        let gamedata = gamedata.display().to_string();
        // The announcement does not name the real-time port, so it is
        // chosen here.
        let realtime = UdpSocket::bind("127.0.0.1:0")?.local_addr()?;
        let port = realtime.port().to_string();
        // It outlasts KSP's boot, and ends with the harness (its standard
        // input closes) or KSP's Goodbye.
        let mut args = vec!["--data-dir", &data, "--gamedata", &gamedata, "--definitions", &definitions, "--realtime-port", &port, "--linger-secs", "600"];
        if set("NOVA_DEV_COMMANDS").is_some_and(|v| v == "1") {
            args.push("--dev-commands");
        }
        // Whose ground, which KSP and an attached server must agree on.
        let terrain = set("NOVA_TERRAIN").filter(|t| !t.is_empty());
        if let Some(terrain) = &terrain {
            args.extend(["--terrain", terrain]);
        }
        let server = ServerProcess::spawn(&bin, &args)?;
        let control: SocketAddr = server.announcement.control.parse().with_context(|| format!("the server's control address {}", server.announcement.control))?;
        let link = Link::start(control, realtime, Profile { rtt, jitter: 0.0, loss: 0.0, seed: 1 }).context("listening for KSP on a second loopback address")?;
        println!("nova-server pid {} at {control}, {:.0} ms of round trip away at {}", server.announcement.pid, rtt * 1e3, link.control);
        Ok(DistantServer { link, server })
    }

    /// What makes a KSP attach to it.
    pub fn ksp_env(&self) -> Vec<(String, String)> {
        vec![
            ("NOVA_SERVER_ATTACH".to_string(), self.link.control.to_string()),
            ("NOVA_SERVER_TOKEN".to_string(), self.server.announcement.token.clone()),
        ]
    }
}
