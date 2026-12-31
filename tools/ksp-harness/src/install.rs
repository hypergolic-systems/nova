//! The test installs the scenarios run on: symlink clones of the base
//! install ([`crate::clone`]) with the test driver and Nova.Client in them.
//! The base is only read.

use crate::clone::{clone_install, parts_in_craft, CloneOptions};
use crate::process::DRIVER_DLL;
use crate::scenario::Install;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The stock parts of the fixture crafts (slice, attitude-stock, pod-hopper,
/// pod-lander, drop) and of the rocket to the Mun, and stock's other landing
/// legs and parachutes: what a pruned install keeps, and so the only parts it
/// is given definitions for. Nova defines many more (data/Parts); a
/// definition for a part KSP did not load is a warning, and the scenarios
/// check that there are none. The attach nodes checked in for servers with
/// no KSP are these parts' (`tool/extract-nodes`), and `client/launch`
/// checks that they are exactly theirs.
const NOVA_PARTS: &[&str] = &[
    "probeCoreOcto.v2", "batteryBankMini", "fuelTankSmallFlat", "fuelTank", "liquidEngine3.v2", "liquidEngine2.v2", "Decoupler.1",
    "RCSblock.01.small", "radialRCSTank", "mk1pod.v2", "landingLeg1", "landingLeg1-2", "miniLandingLeg",
    "Rockomax64.BW", "engineLargeSkipper.v2", "adapterSize2-Size1", "fuelTank.long", "solarPanels5",
    "parachuteSingle", "parachuteRadial", "parachuteLarge", "radialDrogue", "parachuteDrogue",
];
/// Kept for its model only: Nova's own parts load it as their stand-in
/// (parts/), and it has no definition.
const STAND_IN: &str = "structuralPanel1";

/// The repository this harness was built in: its recipes make what an
/// install is given.
pub fn repository() -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    dir.canonicalize().unwrap_or(dir)
}

impl Install {
    pub const ALL: [Install; 4] = [Install::Stock, Install::Pruned, Install::Aero, Install::Full];

    pub fn name(self) -> &'static str {
        match self {
            Install::Stock => "stock",
            Install::Pruned => "pruned",
            Install::Aero => "aero",
            Install::Full => "full",
        }
    }

    /// Where it is, and the variable that says otherwise.
    fn place(self) -> (&'static str, &'static str) {
        match self {
            Install::Stock => ("KSP_HARNESS_FAST_DIR", "target/ksp-fast"),
            Install::Pruned => ("KSP_HARNESS_NOVA_DIR", "target/ksp-nova"),
            Install::Aero => ("KSP_HARNESS_NOVA_AERO_DIR", "target/ksp-nova-aero"),
            Install::Full => ("KSP_HARNESS_NOVA_FULL_DIR", "target/ksp-nova-full"),
        }
    }

    pub fn dir(self) -> PathBuf {
        let (variable, default) = self.place();
        std::env::var_os(variable).map_or_else(|| repository().join(default), PathBuf::from)
    }

    /// The driver's start-up shortcuts it is booted with: the full install
    /// has real textures.
    pub fn fast_boot(self) -> &'static str {
        match self {
            Install::Full => "",
            _ => "stub-textures",
        }
    }
}

fn just(args: &[&str]) -> Result<()> {
    println!("--- just {}", args.join(" "));
    let status = Command::new("just").args(args).current_dir(repository()).status().context("running just")?;
    if !status.success() {
        bail!("`just {}` failed ({status})", args.join(" "));
    }
    Ok(())
}

/// Make `install` afresh from `base`, with this checkout's test driver and
/// Nova.Client. Returns where it is.
pub fn prepare(install: Install, base: &Path) -> Result<PathBuf> {
    let to = install.dir();
    println!("--- the {} install: {}", install.name(), to.display());
    let keep_parts = match install {
        Install::Full => None,
        Install::Stock => Some(parts_in_craft(&base.join("Ships/SPH/Jumping Flea.craft")).or_else(|_| parts_in_craft(&base.join("Ships/VAB/Jumping Flea.craft")))?),
        Install::Pruned | Install::Aero => Some(NOVA_PARTS.iter().copied().chain([STAND_IN]).map(str::to_string).collect()),
    };
    let whole = install == Install::Full;
    clone_install(&CloneOptions { from: base.to_path_buf(), to: to.clone(), no_expansions: !whole, no_kspedia: !whole, keep_parts, force: true })?;

    just(&["test-driver-build"])?;
    let driver = to.join(DRIVER_DLL);
    std::fs::create_dir_all(driver.parent().context("no driver directory")?)?;
    std::fs::copy(repository().join("plugins/Nova.TestDriver/build/Nova.TestDriver.dll"), &driver).context("installing the test driver")?;
    if install == Install::Stock {
        return Ok(to);
    }

    just(&["client-install", to.to_str().context("the install's path is not UTF-8")?])?;
    if matches!(install, Install::Pruned | Install::Aero) {
        prune_definitions(&to.join("GameData/Nova/Data/Parts"))?;
    }
    Ok(to)
}

/// Definitions for the kept parts and Nova's own only, and the groups.
fn prune_definitions(parts: &Path) -> Result<()> {
    let from = repository().join("data/Parts");
    std::fs::remove_dir_all(parts)?;
    std::fs::create_dir_all(parts.join("Stock"))?;
    std::fs::copy(from.join("groups.toml"), parts.join("groups.toml"))?;
    for name in NOVA_PARTS {
        let file = format!("Stock/{name}.toml");
        std::fs::copy(from.join(&file), parts.join(&file)).with_context(|| format!("no definition {file}"))?;
    }
    copy_dir(&from.join("Nova"), &parts.join("Nova"))
}

/// `from` and everything below it, copied to `to`.
pub fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
