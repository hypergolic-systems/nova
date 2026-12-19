//! Journals begun at each load and fed every input after it.

use super::pj;
use crate::core::{Input, Output};

/// Where journals go.
pub trait Sink {
    /// A new journal starts with `header`; the one before it ends.
    fn begin(&mut self, header: pj::Header);
    /// The next input of the current journal.
    fn input(&mut self, input: pj::Input);
}

/// Journals kept in memory, each its records in order (for tests).
#[derive(Debug, Default)]
pub struct MemorySink {
    pub journals: Vec<Vec<pj::Record>>,
}

impl Sink for MemorySink {
    fn begin(&mut self, header: pj::Header) {
        self.journals.push(vec![pj::Record { kind: Some(pj::record::Kind::Header(header)) }]);
    }

    fn input(&mut self, input: pj::Input) {
        if let Some(j) = self.journals.last_mut() {
            j.push(pj::Record { kind: Some(pj::record::Kind::Input(input)) });
        }
    }
}

/// Records what the core was fed: a journal from each load on.
pub struct Recorder<S: Sink> {
    pub sink: S,
    exe_sha256: Vec<u8>,
    exe_path: String,
    /// Whether a journal has begun.
    begun: bool,
}

impl<S: Sink> Recorder<S> {
    /// A recorder stamping its journals as written by the executable at
    /// `exe_path` whose SHA-256 is `exe_sha256`.
    pub fn new(sink: S, exe_sha256: Vec<u8>, exe_path: String) -> Self {
        Recorder { sink, exe_sha256, exe_path, begun: false }
    }

    /// After the core was given `input` at server time `now` and answered
    /// `out`: a load (`out.journal`) begins a journal whose first record is
    /// this input; any other input goes into the current journal, or
    /// nowhere before the first load.
    pub fn after(&mut self, now: f64, input: &Input, out: &Output) {
        if let Some(header) = &out.journal {
            let mut header = header.clone();
            header.executable_sha256 = self.exe_sha256.clone();
            header.executable_path = self.exe_path.clone();
            self.sink.begin(header);
            self.begun = true;
        }
        if self.begun {
            self.sink.input(super::input_to_proto(now, input));
        }
    }
}
