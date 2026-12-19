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
    /// The executable's hash and path, stamped on each header; `None`
    /// leaves them to the sink ([`super::file::FileSink`] fills them in on
    /// its writer thread).
    exe: Option<(Vec<u8>, String)>,
    /// Whether a journal has begun.
    begun: bool,
}

impl<S: Sink> Recorder<S> {
    /// A recorder stamping its journals as written by the executable at
    /// `exe_path` whose SHA-256 is `exe_sha256`.
    pub fn new(sink: S, exe_sha256: Vec<u8>, exe_path: String) -> Self {
        Recorder { sink, exe: Some((exe_sha256, exe_path)), begun: false }
    }

    /// A recorder that leaves each header's executable hash and path to
    /// its sink.
    pub fn stamped_by_sink(sink: S) -> Self {
        Recorder { sink, exe: None, begun: false }
    }

    /// After the core was given `input` at server time `now` and answered
    /// `out`: a load (`out.journal`, taken: the header is moved to the sink,
    /// never copied on the tick's thread) begins a journal whose first
    /// record is this input; any other input goes into the current journal,
    /// or nowhere before the first load. A header that names no kind of load
    /// is a bug: it is logged, and nothing is recorded until the next load.
    /// Whether a journal began.
    pub fn after(&mut self, now: f64, input: &Input, out: &mut Output) -> bool {
        let mut began = false;
        if let Some(mut header) = out.journal.take() {
            if !matches!(pj::LoadKind::try_from(header.kind), Ok(k) if k != pj::LoadKind::Unspecified) {
                log::error!(target: "journal", "a load began a journal of no known kind ({}); nothing is recorded until the next load", header.kind);
                self.begun = false;
                return false;
            }
            if let Some((sha, path)) = &self.exe {
                header.executable_sha256 = sha.clone();
                header.executable_path = path.clone();
            }
            self.sink.begin(header);
            self.begun = true;
            began = true;
        }
        if self.begun {
            self.sink.input(super::input_to_proto(now, input));
        }
        began
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(kind: pj::LoadKind) -> Output {
        Output { journal: Some(pj::Header { kind: kind as i32, ..Default::default() }), ..Default::default() }
    }

    #[test]
    fn a_header_of_no_kind_records_nothing() {
        let mut r = Recorder::new(MemorySink::default(), vec![1], "exe".into());
        r.after(0.0, &Input::Tick, &mut loaded(pj::LoadKind::NewGame));
        r.after(1.0, &Input::Tick, &mut Output::default());
        r.after(2.0, &Input::Tick, &mut loaded(pj::LoadKind::Unspecified));
        r.after(3.0, &Input::Tick, &mut Output::default());
        assert_eq!(r.sink.journals.len(), 1, "no journal of no kind");
        assert_eq!(r.sink.journals[0].len(), 3, "the header and the two inputs before the refused load");
        r.after(4.0, &Input::Tick, &mut loaded(pj::LoadKind::Quickload));
        assert_eq!(r.sink.journals.len(), 2, "the next load records again");
    }

    #[test]
    fn a_sink_stamped_recorder_leaves_the_executable() {
        let mut r = Recorder::stamped_by_sink(MemorySink::default());
        r.after(0.0, &Input::Tick, &mut loaded(pj::LoadKind::NewGame));
        let Some(pj::record::Kind::Header(h)) = &r.sink.journals[0][0].kind else { panic!("a header first") };
        assert!(h.executable_sha256.is_empty() && h.executable_path.is_empty());
    }
}
