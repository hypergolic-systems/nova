//! `ksp-harness scenario`: runs scenarios wherever they need to be run.
//! Flights run with no KSP; what needs one gets its install made and is
//! grouped so that one KSP does for all with the same needs.

use crate::distant::DistantServer;
use crate::flight::{kept_dir, Over};
use crate::install::{copy_dir, prepare, repository};
use crate::plan::{plan, Group};
use crate::process::{LaunchOptions, FASTBOOT_ENV};
use crate::scenario::{run_in_ksp, summarise, Before, Finished, Install, Job, Needs, Run, RunOptions, Scenario};
use anyhow::{bail, Context, Result};
use nova_scripted_client::ServerProcess;
use nova_server::scenery_cache;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct Options {
    /// The install the test installs are cloned from.
    pub base: PathBuf,
    /// Fly flights with KSP in the loop.
    pub ksp: bool,
    pub repeat: usize,
    /// Use the installs as they are.
    pub no_install: bool,
    pub allow_log_errors: bool,
    /// The round trip between KSP and its server, seconds.
    pub rtt_s: Option<f64>,
    pub flight: crate::flight::Settings,
}

/// Where runs leave their files: `target/scenarios/<time>/<suite>/<name>/<repeat>`,
/// the newest under `target/scenarios/latest`.
pub fn results_dir() -> Result<PathBuf> {
    let root = repository().join("target/scenarios");
    let dir = root.join(nova_server::journal::file::run_name(std::time::SystemTime::now(), std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let latest = root.join("latest");
    let _ = std::fs::remove_file(&latest);
    let _ = std::os::unix::fs::symlink(&dir, &latest);
    Ok(dir)
}

/// Runs them all; Ok(true) if every one ran and none failed.
pub fn run(selected: &[&'static Scenario], options: &Options) -> Result<bool> {
    // Whose ground is a scenario's to say (`Needs::env`): not the shell's,
    // which every KSP and every server started here would inherit.
    std::env::remove_var("NOVA_TERRAIN");
    let dir = results_dir()?;
    for s in selected {
        println!("=== scenario {}: {}", s.name, s.about);
    }
    println!("results: {}", dir.display());
    let groups = plan(selected, options.ksp, options.repeat);
    // Said at the end too, where the results are read.
    let synthetic = (options.flight.over == Over::Any && groups.iter().any(|g| g.ksp.is_none() && g.runs.iter().any(|(s, _)| matches!(s.run, Run::Flight(_)))) && !kept_dir().is_dir())
        .then(|| format!("!!! flights are over SYNTHETIC ground: no real ground is kept in {}", kept_dir().display()));
    synthetic.iter().for_each(|s| println!("{s}"));
    let mut installs: BTreeMap<Install, PathBuf> = BTreeMap::new();
    let (mut jobs, mut results) = (Vec::new(), Vec::new());
    for (n, group) in groups.into_iter().enumerate() {
        let mine: Vec<Job> = group.runs.iter().map(|(scenario, repeat)| Job { scenario, repeat: *repeat, dir: dir.join(scenario.name).join(repeat.to_string()) }).collect();
        // One group's trouble is its own: the others still run.
        match run_group(&group, &mine, &dir.join(format!("ksp-{n}")), &mut installs, options) {
            Ok(finished) => results.extend(finished),
            Err(e) => println!("\n!!! {e:#}"),
        }
        jobs.extend(mine);
    }
    let ok = summarise(&jobs, &results);
    println!("=== {} run(s), {}", jobs.len(), dir.display());
    synthetic.iter().for_each(|s| println!("{s}"));
    Ok(ok)
}

fn run_group(group: &Group, jobs: &[Job], run_dir: &Path, installs: &mut BTreeMap<Install, PathBuf>, options: &Options) -> Result<Vec<Finished>> {
    let Some(needs) = group.ksp else {
        if options.rtt_s.is_some() {
            bail!("a flight with no KSP has no network to delay: --rtt-ms goes with --ksp");
        }
        return Ok(jobs.iter().map(|job| crate::flight::without_ksp(job, &options.flight)).collect());
    };
    let ksp_dir = match installs.get(&needs.install) {
        Some(dir) => dir.clone(),
        None => {
            let dir = if options.no_install { needs.install.dir() } else { prepare(needs.install, &options.base)? };
            installs.insert(needs.install, dir.clone());
            dir
        }
    };
    let world = Around::make(&needs, &ksp_dir, run_dir)?;
    let mut env: Vec<(String, String)> = needs.env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    env.extend(world.env.iter().cloned());
    if !needs.install.fast_boot().is_empty() {
        env.push((FASTBOOT_ENV.to_string(), needs.install.fast_boot().to_string()));
    }
    // Lives until the scenarios are done, and KSP with them.
    let distant = match options.rtt_s {
        Some(_) if needs.before == Before::AttachedServer || env.iter().any(|(name, _)| name == "NOVA_SERVER_ATTACH" || name == "NOVA_SERVER_BIN") => {
            bail!("{} is about how the server is reached: it does not go with --rtt-ms", group.runs[0].0.name)
        }
        Some(rtt) => Some(DistantServer::start(&ksp_dir, rtt, &env)?),
        None => None,
    };
    env.extend(distant.iter().flat_map(DistantServer::ksp_env));
    let launch = LaunchOptions { ksp_dir, run_dir: run_dir.to_path_buf(), port: crate::AUTO_PORT, env, args: Vec::new(), detach: false };
    run_in_ksp(jobs, &RunOptions { launch, attach: false, allow_log_errors: options.allow_log_errors, boot_profile: false })
}

/// Where the mod has its server keep saves and scenery on an install.
fn data_dir(ksp_dir: &Path) -> PathBuf {
    ksp_dir.join("NovaData")
}

/// What a scenario's KSP needs around it ([`Before`]), there until dropped.
struct Around {
    env: Vec<(String, String)>,
    _server: Option<ServerProcess>,
    _aside: Option<Aside>,
}

/// A file of an install, elsewhere until this is dropped.
struct Aside {
    from: PathBuf,
    to: PathBuf,
}

impl Aside {
    fn put(from: PathBuf, to: PathBuf) -> Result<Aside> {
        std::fs::rename(&from, &to).with_context(|| format!("moving {} aside", from.display()))?;
        Ok(Aside { from, to })
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        if let Err(e) = std::fs::rename(&self.to, &self.from) {
            println!("could not put {} back: {e}", self.from.display());
        }
    }
}

impl Around {
    fn make(needs: &Needs, ksp_dir: &Path, run_dir: &Path) -> Result<Around> {
        let mut around = Around { env: Vec::new(), _server: None, _aside: None };
        match needs.before {
            Before::Nothing => {}
            Before::NoScenery => match std::fs::remove_dir_all(scenery_cache::dir(&data_dir(ksp_dir))) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).context("removing the cached scenery"),
                _ => {}
            },
            Before::Scenery => {
                let dir = scenery_cache::dir(&data_dir(ksp_dir));
                if !std::fs::read_dir(&dir).is_ok_and(|mut files| files.next().is_some()) {
                    bail!("{} holds no scenery from an earlier KSP: run the whole suite (`just scenario scenery`)", dir.display());
                }
            }
            Before::MissingPartDefinitions => {
                let dir = run_dir.join("definitions");
                copy_dir(&ksp_dir.join("GameData/Nova/Data"), &dir)?;
                let extra = "part = \"novaHarnessNoSuchPart\"\ngroup = \"structural.separation\"\ndry_mass_kg = 1\n[structure]\nbreaking_force_kn = 22\nbreaking_torque_knm = 22\ncrash_tolerance_m_s = 9\n";
                std::fs::write(dir.join("Parts/noSuchPart.toml"), extra)?;
                around.env.push(("NOVA_DEFINITIONS".into(), dir.display().to_string()));
            }
            Before::NoTerrainLibrary => {
                let library = format!("{}NovaTerrain{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
                around._aside = Some(Aside::put(ksp_dir.join("GameData/Nova").join(&library), ksp_dir.join(format!("{library}.aside")))?);
            }
            Before::AttachedServer | Before::AttachedServerOnStocksGround => {
                let data = run_dir.join("server");
                std::fs::create_dir_all(&data)?;
                let text = |p: &Path| p.to_str().map(str::to_string).context("a path that is not UTF-8");
                let (data, gamedata) = (text(&data)?, text(&ksp_dir.join("GameData"))?);
                let mut args = vec![
                    "--token", "attachtest", "--no-parent-watch", "--linger-secs", "600", "--dev-commands",
                    "--data-dir", &data, "--gamedata", &gamedata,
                ];
                if needs.before == Before::AttachedServerOnStocksGround {
                    args.extend(["--terrain", "ksp"]);
                }
                let server = ServerProcess::spawn(&ksp_dir.join("GameData/Nova/bin/nova-server"), &args)?;
                around.env.push(("NOVA_SERVER_ATTACH".into(), server.announcement.control.clone()));
                around.env.push(("NOVA_SERVER_TOKEN".into(), "attachtest".into()));
                around._server = Some(server);
            }
        }
        Ok(around)
    }
}
