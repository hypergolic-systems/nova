//! Journals on disk: `<data dir>/journal/<run>-<n>-<kind>.nvj`, each a
//! file of length-delimited [`pj::Record`]s, written on a thread of its own
//! so that recording never holds up the tick loop.
//!
//! - `<run>`: the server's start, UTC `YYYYMMDDTHHMMSSZ`, then `-<pid>`
//!   ([`run_name`]).
//! - `<n>`: the journal's number in the run, three digits from 001.
//! - `<kind>`: what began it ([`super::kind_name`]).
//!
//! At a server's start [`prune`] keeps the newest previous run's files and
//! deletes the rest; a run keeps everything it writes.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use prost::Message as _;

use super::pj;
use super::recorder::Sink;

/// The extension of a journal file.
pub const EXTENSION: &str = "nvj";
/// The longest a written record waits in the buffer before it is flushed.
const FLUSH_EVERY: Duration = Duration::from_secs(1);

enum Msg {
    Begin(PathBuf, pj::Header),
    Input(pj::Input),
}

/// A [`Sink`] writing each journal to its own file in a directory, from a
/// writer thread. The executable's hash and path, which the recorder leaves
/// to it, are filled in there (the hash read once, as the thread starts).
pub struct FileSink {
    dir: PathBuf,
    run: String,
    /// Journals begun in this run.
    count: u32,
    current: Arc<Mutex<Option<PathBuf>>>,
    tx: Option<mpsc::Sender<Msg>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FileSink {
    /// A sink writing the journals of run `run` into `dir` (made when the
    /// first journal begins).
    pub fn start(dir: PathBuf, run: String) -> FileSink {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new().name("nova-journal".into()).spawn(move || write_loop(rx)).map_err(|e| log::error!(target: "journal", "cannot start the journal's writer: {e}; nothing is recorded")).ok();
        let tx = thread.is_some().then_some(tx);
        FileSink {
            dir,
            run,
            count: 0,
            current: Arc::new(Mutex::new(None)),
            tx,
            thread,
        }
    }

    /// The file being written: the journal begun last.
    pub fn current(&self) -> Option<PathBuf> {
        self.current.lock().ok().and_then(|c| c.clone())
    }

    fn send(&mut self, msg: Msg) {
        if let Some(tx) = &self.tx {
            if tx.send(msg).is_err() {
                log::error!(target: "journal", "the journal's writer has stopped; nothing more is recorded");
                self.tx = None;
            }
        }
    }
}

impl Sink for FileSink {
    fn begin(&mut self, header: pj::Header) {
        let kind = pj::LoadKind::try_from(header.kind).unwrap_or(pj::LoadKind::Unspecified);
        self.count += 1;
        let path = self.dir.join(format!(
            "{}-{:03}-{}.{EXTENSION}",
            self.run,
            self.count,
            super::kind_name(kind)
        ));
        if let Ok(mut c) = self.current.lock() {
            *c = Some(path.clone());
        }
        self.send(Msg::Begin(path, header));
    }

    fn input(&mut self, input: pj::Input) {
        self.send(Msg::Input(input));
    }
}

impl Drop for FileSink {
    /// What was sent is written and flushed before the sink is gone.
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The SHA-256 of the running executable, and its path: what a journal's
/// header is stamped with, and what a replay compares it with (an empty
/// hash when the file cannot be read). On Linux the bytes are read through
/// `/proc/self/exe`, which is the file the process runs even when the
/// path has since been replaced by a rebuild; elsewhere from the path.
pub fn executable() -> (Vec<u8>, String) {
    use sha2::{Digest, Sha256};
    let path = std::env::current_exe();
    let read_from: Result<PathBuf, String> = if cfg!(target_os = "linux") {
        Ok(PathBuf::from("/proc/self/exe"))
    } else {
        path.as_ref().map(Clone::clone).map_err(|e| e.to_string())
    };
    let shown = path.as_ref().map_or_else(|_| String::new(), |p| p.display().to_string());
    let hash = match read_from.and_then(|p| std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))) {
        Ok(bytes) => Sha256::digest(&bytes).to_vec(),
        Err(e) => {
            log::error!(target: "journal", "cannot read the server's executable {shown} ({e}): its journals carry no hash");
            Vec::new()
        }
    };
    (hash, shown)
}

fn write_loop(rx: mpsc::Receiver<Msg>) {
    // Read as the sink starts, while the file is the one this process runs
    // (and on this thread, not the tick's).
    let (sha, exe_path) = executable();
    let mut file: Option<(PathBuf, std::io::BufWriter<std::fs::File>)> = None;
    let mut last_flush = Instant::now();
    let mut buf = Vec::new();
    loop {
        let msg = match rx.recv_timeout(FLUSH_EVERY) {
            Ok(m) => Some(m),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let mut flush_now = false;
        match msg {
            Some(Msg::Begin(path, mut header)) => {
                flush(&mut file);
                header.executable_sha256 = sha.clone();
                header.executable_path = exe_path.clone();
                file = open(&path);
                buf.clear();
                pj::Record {
                    kind: Some(pj::record::Kind::Header(header)),
                }
                .encode_length_delimited(&mut buf)
                .expect("a Vec grows");
                write(&mut file, &buf);
                flush_now = true;
            }
            Some(Msg::Input(input)) => {
                buf.clear();
                pj::Record {
                    kind: Some(pj::record::Kind::Input(input)),
                }
                .encode_length_delimited(&mut buf)
                .expect("a Vec grows");
                write(&mut file, &buf);
            }
            None => {}
        }
        if flush_now || last_flush.elapsed() >= FLUSH_EVERY {
            flush(&mut file);
            last_flush = Instant::now();
        }
    }
    flush(&mut file);
}

fn open(path: &Path) -> Option<(PathBuf, std::io::BufWriter<std::fs::File>)> {
    let made = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        });
    match made {
        Ok(f) => {
            log::info!(target: "journal", "recording {}", path.display());
            Some((path.to_path_buf(), std::io::BufWriter::new(f)))
        }
        Err(e) => {
            log::error!(target: "journal", "cannot write the journal {}: {e}; this journal is not recorded", path.display());
            None
        }
    }
}

fn write(file: &mut Option<(PathBuf, std::io::BufWriter<std::fs::File>)>, bytes: &[u8]) {
    if let Some((path, w)) = file {
        if let Err(e) = w.write_all(bytes) {
            log::error!(target: "journal", "cannot write the journal {}: {e}; the rest of it is not recorded", path.display());
            *file = None;
        }
    }
}

fn flush(file: &mut Option<(PathBuf, std::io::BufWriter<std::fs::File>)>) {
    if let Some((path, w)) = file {
        if let Err(e) = w.flush() {
            log::error!(target: "journal", "cannot write the journal {}: {e}; the rest of it is not recorded", path.display());
            *file = None;
        }
    }
}

/// Every complete record in a journal's bytes, and, where the bytes end in
/// a record that was cut off (a server killed mid-write) or will not
/// decode, a note naming the byte offset it starts at.
pub fn read_journal(bytes: &[u8]) -> (Vec<pj::Record>, Option<String>) {
    let mut records = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let mut rest = &bytes[at..];
        let len = match prost::encoding::decode_varint(&mut rest) {
            Ok(len) => len,
            Err(_) => return (
                records,
                Some(format!(
                    "the journal is cut off at byte {at}: its last record's length is incomplete"
                )),
            ),
        };
        let start = bytes.len() - rest.len();
        let Some(end) = usize::try_from(len)
            .ok()
            .and_then(|l| start.checked_add(l))
            .filter(|e| *e <= bytes.len())
        else {
            return (records, Some(format!("the journal is cut off at byte {at}: its last record ({len} bytes) is incomplete")));
        };
        match pj::Record::decode(&bytes[start..end]) {
            Ok(r) => records.push(r),
            Err(e) => return (
                records,
                Some(format!(
                    "the record at byte {at} does not decode ({e}); the journal is read up to it"
                )),
            ),
        }
        at = end;
    }
    (records, None)
}

/// A journal file's run, `(time, pid)`, from its name, if it is one.
fn run_of(name: &str) -> Option<(&str, u32)> {
    let stem = name.strip_suffix(EXTENSION)?.strip_suffix('.')?;
    let mut parts = stem.splitn(4, '-');
    let time = parts.next()?;
    let pid = parts.next()?.parse().ok()?;
    let n = parts.next()?;
    let _kind = parts.next()?;
    (time.len() == 16 && n.len() == 3).then_some((time, pid))
}

/// Delete every journal in `dir` whose run is neither `current_run` nor the
/// newest of the others.
pub fn prune(dir: &Path, current_run: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let files: Vec<(PathBuf, (String, u32))> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let (time, pid) = run_of(&name)?;
            Some((e.path(), (time.to_string(), pid)))
        })
        .collect();
    let current =
        run_of(&format!("{current_run}-000-x.{EXTENSION}")).map(|(t, p)| (t.to_string(), p));
    let previous = files
        .iter()
        .map(|(_, r)| r)
        .filter(|r| Some(*r) != current.as_ref())
        .max()
        .cloned();
    for (path, run) in &files {
        if Some(run) != current.as_ref() && Some(run) != previous.as_ref() {
            match std::fs::remove_file(path) {
                Ok(()) => {
                    log::info!(target: "journal", "deleted the old journal {}", path.display())
                }
                Err(e) => {
                    log::warn!(target: "journal", "cannot delete the old journal {}: {e}", path.display())
                }
            }
        }
    }
}

/// A run's name: its start in UTC as `YYYYMMDDTHHMMSSZ`, then `-<pid>`.
pub fn run_name(started: SystemTime, pid: u32) -> String {
    let secs = started
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let (y, m, d) = civil_from_days(days as i64);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z-{pid}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// The Gregorian date `days` after 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_record(now: f64) -> pj::Record {
        pj::Record {
            kind: Some(pj::record::Kind::Input(pj::Input {
                now,
                ..Default::default()
            })),
        }
    }

    fn header_record() -> pj::Record {
        pj::Record {
            kind: Some(pj::record::Kind::Header(pj::Header {
                build: "b".into(),
                kind: pj::LoadKind::Quickload as i32,
                ..Default::default()
            })),
        }
    }

    #[test]
    fn a_record_round_trips() {
        let records = vec![header_record(), input_record(1.5)];
        let mut bytes = Vec::new();
        for r in &records {
            r.encode_length_delimited(&mut bytes).unwrap();
        }
        let (read, note) = read_journal(&bytes);
        assert_eq!(read, records);
        assert_eq!(note, None);
    }

    #[test]
    fn truncated_journal_reads_to_last_record() {
        let records = vec![header_record(), input_record(1.0), input_record(2.0)];
        let mut bytes = Vec::new();
        let mut third_at = 0;
        for (i, r) in records.iter().enumerate() {
            if i == 2 {
                third_at = bytes.len();
            }
            r.encode_length_delimited(&mut bytes).unwrap();
        }
        bytes.truncate(third_at + 5);
        let (read, note) = read_journal(&bytes);
        assert_eq!(read, records[..2].to_vec());
        let note = note.expect("a note on the cut-off record");
        assert!(note.contains(&third_at.to_string()), "{note}");
    }

    fn touch(dir: &std::path::Path, name: &str) {
        std::fs::write(dir.join(name), b"").unwrap();
    }

    #[test]
    fn prune_keeps_previous_run() {
        let dir = std::env::temp_dir().join(format!("nova-journal-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = "20261201T100000Z-900";
        let b = "20261202T100000Z-12";
        let c = "20261203T100000Z-5";
        for run in [a, b, c] {
            touch(&dir, &format!("{run}-001-new-game.nvj"));
            touch(&dir, &format!("{run}-002-revert-launch.nvj"));
        }
        touch(&dir, "notes.txt");
        prune(&dir, c);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        let mut expected: Vec<String> = [b, c]
            .iter()
            .flat_map(|r| {
                [
                    format!("{r}-001-new-game.nvj"),
                    format!("{r}-002-revert-launch.nvj"),
                ]
            })
            .collect();
        expected.push("notes.txt".into());
        expected.sort();
        assert_eq!(left, expected);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn run_name_sorts_by_time() {
        use std::time::{Duration, UNIX_EPOCH};
        // 2026-12-19 08:07:06 UTC.
        let t = UNIX_EPOCH + Duration::from_secs(1_797_667_626);
        assert_eq!(run_name(t, 42), "20261219T080706Z-42");
        assert_eq!(run_name(UNIX_EPOCH, 1), "19700101T000000Z-1");
        let names: Vec<String> = [0u64, 59, 3_600, 86_399, 86_400, 31_536_000, 1_797_667_626]
            .iter()
            .map(|s| run_name(UNIX_EPOCH + Duration::from_secs(*s), 7))
            .collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }

    #[test]
    fn a_file_sink_writes_each_journal_to_its_own_file() {
        let dir = std::env::temp_dir().join(format!("nova-journal-sink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut sink = FileSink::start(dir.clone(), "20261219T080706Z-42".into());
        assert_eq!(sink.current(), None);
        sink.begin(pj::Header {
            kind: pj::LoadKind::NewGame as i32,
            ..Default::default()
        });
        sink.input(pj::Input {
            now: 1.0,
            ..Default::default()
        });
        sink.begin(pj::Header {
            kind: pj::LoadKind::RevertLaunch as i32,
            ..Default::default()
        });
        sink.input(pj::Input {
            now: 2.0,
            ..Default::default()
        });
        sink.input(pj::Input {
            now: 3.0,
            ..Default::default()
        });
        let second = dir.join("20261219T080706Z-42-002-revert-launch.nvj");
        assert_eq!(sink.current(), Some(second.clone()));
        drop(sink);
        let (first, note) =
            read_journal(&std::fs::read(dir.join("20261219T080706Z-42-001-new-game.nvj")).unwrap());
        assert_eq!((first.len(), note), (2, None));
        let (records, note) = read_journal(&std::fs::read(&second).unwrap());
        assert_eq!((records.len(), note), (3, None));
        let Some(pj::record::Kind::Header(h)) = &records[0].kind else {
            panic!("a header first")
        };
        {
            use sha2::{Digest, Sha256};
            let own = Sha256::digest(std::fs::read(std::env::current_exe().unwrap()).unwrap()).to_vec();
            assert_eq!(h.executable_sha256, own, "the writer stamps the executable's SHA-256");
        }
        assert_eq!(
            h.executable_path,
            std::env::current_exe().unwrap().display().to_string()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
