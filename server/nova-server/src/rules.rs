//! The game's rules a server can be told to relax, for test flights
//! (`nova-server --debug`; specs/architecture.md §4). They change what the
//! game does and are part of a server's configuration
//! ([`crate::core::Config::rules`]), so a journal carries them and a replay
//! follows them. Development commands (`--dev-commands`) are another
//! matter: they add tools and change no rule.

/// Each is off in the game as it is meant to be played.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    /// A kerbal whose part or vessel is lost is available again instead of
    /// dying, and one who had died comes back to life when a world is
    /// loaded (the exception to crew.md CREW-5).
    pub immortal_crew: bool,
}

impl Rules {
    /// Every rule relaxed (`--debug`).
    pub fn debug() -> Rules {
        Rules { immortal_crew: true }
    }

    /// The relaxed rules, as the server's log names them.
    pub fn relaxed(&self) -> Vec<&'static str> {
        let Rules { immortal_crew } = *self;
        [(immortal_crew, "immortal crew")].into_iter().filter(|(on, _)| *on).map(|(_, name)| name).collect()
    }
}
