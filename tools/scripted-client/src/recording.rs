//! A recording of the real-time channel, for replaying a viewer against it
//! (Task 12's C# replay of the playout and prediction reads it).
//!
//! # The file (`stream.bin`)
//!
//! A sequence of records, nothing before the first and nothing after the
//! last, each:
//!
//! | bytes | what |
//! |---|---|
//! | 1 | kind: 1 a snapshot as the client received it, 2 a snapshot as the server sent it (the truth, every one, before any delay or loss), 3 a `ClientPacket` as the client sent it, 4 a body the client knows (for prediction's gravity) |
//! | 8 | f64, little-endian: the client's clock when it arrived (1), when the proxy took it from the server (2), or when it was sent (3); seconds, one origin for the whole file |
//! | 4 | u32, little-endian: the length of what follows |
//! | n | the message, protobuf (`proto/nova_realtime.proto`): `Snapshot` for 1 and 2, `ClientPacket` for 3; for 4, the body's index (u32) and its μ in m³/s² (f64), little-endian ([`body`]) |
//!
//! Records are in the order they happened. The truth (2) and what the
//! client received (1) are of the same server's stream: a snapshot that the
//! network lost is in 2 and not in 1; one it delayed is in 1 later.

use std::io::Write;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Received = 1,
    Truth = 2,
    Sent = 3,
    Body = 4,
}

/// A body record's message: its index and μ.
pub fn body(index: u32, mu: f64) -> Vec<u8> {
    let mut out = index.to_le_bytes().to_vec();
    out.extend_from_slice(&mu.to_le_bytes());
    out
}

#[derive(Clone, Debug, Default)]
pub struct Recording {
    pub records: Vec<(Kind, f64, Vec<u8>)>,
}

impl Recording {
    pub fn push(&mut self, kind: Kind, at: f64, bytes: Vec<u8>) {
        self.records.push((kind, at, bytes));
    }

    /// The records in time order, in the file's format.
    pub fn encode(&self) -> Vec<u8> {
        let mut records: Vec<&(Kind, f64, Vec<u8>)> = self.records.iter().collect();
        records.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut out = Vec::new();
        for (kind, at, bytes) in records {
            out.push(*kind as u8);
            out.extend_from_slice(&at.to_le_bytes());
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(bytes);
        }
        out
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::File::create(path)?.write_all(&self.encode())
    }

    /// Read a file back.
    pub fn decode(mut bytes: &[u8]) -> Option<Recording> {
        let mut r = Recording::default();
        while !bytes.is_empty() {
            let kind = match bytes.first()? {
                1 => Kind::Received,
                2 => Kind::Truth,
                3 => Kind::Sent,
                4 => Kind::Body,
                _ => return None,
            };
            let at = f64::from_le_bytes(bytes.get(1..9)?.try_into().ok()?);
            let n = u32::from_le_bytes(bytes.get(9..13)?.try_into().ok()?) as usize;
            r.push(kind, at, bytes.get(13..13 + n)?.to_vec());
            bytes = &bytes[13 + n..];
        }
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_reads_back_as_written() {
        let mut r = Recording::default();
        r.push(Kind::Truth, 1.5, vec![1, 2, 3]);
        r.push(Kind::Sent, 0.5, vec![]);
        r.push(Kind::Received, 2.0, vec![9; 300]);
        let back = Recording::decode(&r.encode()).unwrap();
        assert_eq!(back.records.iter().map(|x| x.1).collect::<Vec<_>>(), vec![0.5, 1.5, 2.0]);
        assert_eq!(back.records[2].2, vec![9; 300]);
        assert!(Recording::decode(&[7]).is_none());
    }
}
