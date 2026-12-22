//! The black box: journals of the server's inputs, and their replay
//! (docs/superpowers/specs/2026-12-19-black-box-design.md).
//!
//! - [`input`]: the core's [`crate::core::Input`] to and from a journal record.
//! - [`recorder`]: journals begun at each load and fed every input after it.
//! - [`replay`]: a journal fed again through a restored core.
//! - [`cli`]: `nova-server replay`, the replay as a command.

pub mod cli;
pub mod file;
pub mod input;
pub mod recorder;
pub mod replay;

pub use file::{read_journal, FileSink};
pub use input::{input_from_proto, input_to_proto, kind_name};
pub use nova_proto::journal as pj;
pub use recorder::{MemorySink, Recorder, Sink};
pub use replay::Replay;

use crate::core::Config;
use crate::rules::Rules;

/// The server's configuration as a journal's header holds it.
pub fn config_to_proto(c: &Config) -> pj::ServerConfig {
    pj::ServerConfig {
        data_dir: c.data_dir.to_string_lossy().into_owned(),
        dev: c.dev,
        dev_commands: c.dev_commands,
        token: c.token.clone(),
        build: c.build.clone(),
        instance: c.instance.clone(),
        topics_url: c.topics_url.clone(),
        log_path: c.log_path.clone(),
        immortal_crew: c.rules.immortal_crew,
        nova_terrain: c.nova_terrain,
    }
}

/// The configuration a journal was recorded with, on `data_dir` (a replay
/// never writes to the recorded one), recording nothing.
pub fn recorded_config(c: &pj::ServerConfig, data_dir: std::path::PathBuf) -> Config {
    Config {
        data_dir,
        dev: c.dev,
        dev_commands: c.dev_commands,
        token: c.token.clone(),
        build: c.build.clone(),
        instance: c.instance.clone(),
        topics_url: c.topics_url.clone(),
        log_path: c.log_path.clone(),
        journal: false,
        nova_terrain: c.nova_terrain,
        rules: Rules { immortal_crew: c.immortal_crew },
    }
}
