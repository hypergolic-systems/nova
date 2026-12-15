//! KSP's log, as the mod streams it (`KspLog` on the control channel), into
//! `<data dir>/ksp.log`: one file per KSP session, started again when a
//! client is welcomed.
//!
//! This is IO, so it is the network layer's (`net.rs`), never the core's.
//! The writing is done on a thread of its own so that a slow disk does not
//! hold the loop that feeds the core. A file that cannot be opened or
//! written is said once in the server's own log (target `ksp`) and the
//! lines are dropped; it never stops the server.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nova_proto::control as cp;
use prost::Message as _;

use crate::logging::utc_millis;

/// Bytes of batches queued for the writer before more are dropped: a stalled
/// disk and a peer that keeps sending must not grow the server without end.
const MAX_IN_FLIGHT: usize = 64 << 20;
/// What a queued job is counted as beyond its encoded size, so that empty
/// batches are bounded too.
const JOB_OVERHEAD: usize = 64;
/// How long shutdown waits for the queue to be written.
const FINISH_WAIT: Duration = Duration::from_secs(3);

enum Job {
    /// A new session: truncate the file. Never dropped: the channel is
    /// unbounded and the bound is on the bytes of `Lines`.
    Start,
    Lines(cp::KspLog, usize),
}

/// The handle the network layer holds.
pub struct KspLogFile {
    tx: Sender<Job>,
    in_flight: Arc<AtomicUsize>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// A batch was dropped because the writer is behind; said once a session.
    overflow_said: bool,
}

impl KspLogFile {
    /// The file is `<data_dir>/ksp.log`; nothing is written until [`start`].
    ///
    /// [`start`]: KspLogFile::start
    pub fn new(data_dir: &Path) -> Self {
        let (tx, rx) = channel();
        let in_flight = Arc::new(AtomicUsize::new(0));
        let file = path(data_dir);
        let counter = in_flight.clone();
        let thread = match std::thread::Builder::new().name("ksp-log".into()).spawn(move || write_loop(&file, rx, &counter)) {
            Ok(t) => Some(t),
            Err(e) => {
                log::warn!(target: "ksp", "KSP's log will not be written: no thread for it: {e}");
                None
            }
        };
        KspLogFile { tx, in_flight, thread, overflow_said: false }
    }

    /// Write what is queued and stop: the last lines before KSP's Goodbye
    /// are the ones most worth having. A disk that does not answer within
    /// [`FINISH_WAIT`] is given up on.
    pub fn finish(self) {
        let KspLogFile { tx, thread, .. } = self;
        drop(tx);
        let Some(t) = thread else { return };
        let until = Instant::now() + FINISH_WAIT;
        while !t.is_finished() {
            if Instant::now() > until {
                log::warn!(target: "ksp", "KSP's log was not written out within {FINISH_WAIT:?}; giving up on the rest");
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = t.join();
    }

    /// A KSP session begins: the file starts again.
    pub fn start(&mut self) {
        self.overflow_said = false;
        let _ = self.tx.send(Job::Start);
    }

    pub fn write(&mut self, batch: cp::KspLog) {
        let size = batch.encoded_len() + JOB_OVERHEAD;
        let before = self.in_flight.fetch_add(size, Ordering::AcqRel);
        if before + size > MAX_IN_FLIGHT {
            self.in_flight.fetch_sub(size, Ordering::AcqRel);
            if !self.overflow_said {
                self.overflow_said = true;
                log::warn!(target: "ksp", "KSP's log is arriving faster than it can be written; dropping some of it");
            }
            return;
        }
        if self.tx.send(Job::Lines(batch, size)).is_err() {
            self.in_flight.fetch_sub(size, Ordering::AcqRel);
        }
    }
}

fn write_loop(path: &Path, rx: Receiver<Job>, in_flight: &AtomicUsize) {
    let mut file: Option<BufWriter<File>> = None;
    // The failure has been said (once per session).
    let mut failed = false;
    let fail = |failed: &mut bool, what: &str, e: std::io::Error| {
        if !*failed {
            *failed = true;
            log::warn!(target: "ksp", "cannot {what} {}: {e}; KSP's log is not kept", path.display());
        }
    };
    while let Ok(job) = rx.recv() {
        match job {
            Job::Start => {
                failed = false;
                file = None;
                match open(path) {
                    Ok(f) => file = Some(BufWriter::new(f)),
                    Err(e) => fail(&mut failed, "open", e),
                }
            }
            Job::Lines(batch, size) => {
                if let Some(f) = file.as_mut() {
                    let written = write_batch(f, &batch).and_then(|()| f.flush());
                    if let Err(e) = written {
                        fail(&mut failed, "write", e);
                        file = None;
                    }
                }
                drop(batch);
                in_flight.fetch_sub(size, Ordering::AcqRel);
            }
        }
    }
}

fn open(path: &Path) -> std::io::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    OpenOptions::new().create(true).write(true).truncate(true).open(path)
}

fn kind_name(kind: i32) -> &'static str {
    match cp::KspLogKind::try_from(kind) {
        Ok(cp::KspLogKind::Log) => "Log",
        Ok(cp::KspLogKind::Warning) => "Warning",
        Ok(cp::KspLogKind::Error) => "Error",
        Ok(cp::KspLogKind::Assert) => "Assert",
        Ok(cp::KspLogKind::Exception) => "Exception",
        _ => "Unknown",
    }
}

/// One line per message, `<UTC time> [<kind>] <text>`, then the stack trace
/// indented beneath it.
pub fn write_batch(w: &mut impl Write, batch: &cp::KspLog) -> std::io::Result<()> {
    if batch.dropped > 0 {
        writeln!(w, "{} lines of KSP's log were lost before these (the mod's queue was full)", batch.dropped)?;
    }
    for line in &batch.lines {
        writeln!(w, "{} [{}] {}", utc_millis(line.unix_ms), kind_name(line.kind), line.text.trim_end_matches(['\r', '\n']))?;
        for frame in line.stack_trace.lines().filter(|l| !l.trim().is_empty()) {
            writeln!(w, "    {frame}")?;
        }
    }
    Ok(())
}

/// Where the file is, for a data directory.
pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join("ksp.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_lines_with_their_stack_traces_indented() {
        let batch = cp::KspLog {
            dropped: 0,
            lines: vec![
                cp::KspLogLine { unix_ms: 0, kind: cp::KspLogKind::Log as i32, text: "hello\n".into(), stack_trace: String::new() },
                cp::KspLogLine { unix_ms: 1_001, kind: 99, text: "odd".into(), stack_trace: "a\r\n\nb\n".into() },
                // A peer's nonsense time is formatted, not a panic.
                cp::KspLogLine { unix_ms: i64::MIN, kind: 0, text: String::new(), stack_trace: String::new() },
            ],
        };
        let mut out = Vec::new();
        write_batch(&mut out, &batch).unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[..4], ["1970-01-01T00:00:00.000Z [Log] hello", "1970-01-01T00:00:01.001Z [Unknown] odd", "    a", "    b"]);
        assert_eq!(lines.len(), 5);
    }
}
