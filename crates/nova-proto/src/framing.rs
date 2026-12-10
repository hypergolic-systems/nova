//! Control-channel framing: a 4-byte little-endian length, then that many
//! bytes of protobuf (protobuf-net's `PrefixStyle.Fixed32`).
//!
//! The blocking functions here are used by the scripted client. The server
//! does the same thing on tokio streams, sharing [`MAX_FRAME`] and
//! [`check_len`].

use std::io::{self, Read, Write};

use prost::Message;

/// Largest frame either side will accept.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

/// Validates a length prefix.
pub fn check_len(len: u32) -> io::Result<usize> {
    let len = len as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame of {len} bytes exceeds the {MAX_FRAME} byte limit"),
        ));
    }
    Ok(len)
}

/// Encodes one message with its length prefix.
pub fn encode<M: Message>(msg: &M) -> Vec<u8> {
    let len = msg.encoded_len();
    let mut buf = Vec::with_capacity(4 + len);
    buf.extend_from_slice(&(len as u32).to_le_bytes());
    // Encoding into a Vec cannot fail: it grows.
    let _ = msg.encode(&mut buf);
    buf
}

pub fn write<M: Message, W: Write>(w: &mut W, msg: &M) -> io::Result<()> {
    w.write_all(&encode(msg))
}

/// Reads one message. `Ok(None)` is a clean end of stream at a frame
/// boundary.
pub fn read<M: Message + Default, R: Read>(r: &mut R) -> io::Result<Option<M>> {
    let mut head = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        match r.read(&mut head[got..])? {
            0 if got == 0 => return Ok(None),
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => got += n,
        }
    }
    let len = check_len(u32::from_le_bytes(head))?;
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    M::decode(body.as_slice())
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{client_to_server, ClientToServer, Hello};

    #[test]
    fn round_trips_and_reports_clean_eof() {
        let msg = ClientToServer {
            kind: Some(client_to_server::Kind::Hello(Hello {
                protocol: 1,
                client: "t".into(),
                ..Default::default()
            })),
        };
        let mut bytes = encode(&msg);
        bytes.extend(encode(&msg));
        let mut r = bytes.as_slice();
        assert_eq!(read::<ClientToServer, _>(&mut r).unwrap(), Some(msg.clone()));
        assert_eq!(read::<ClientToServer, _>(&mut r).unwrap(), Some(msg));
        assert_eq!(read::<ClientToServer, _>(&mut r).unwrap(), None);
    }

    #[test]
    fn rejects_truncated_oversized_and_garbage_frames() {
        let mut r: &[u8] = &[5, 0, 0, 0, 1, 2];
        assert!(read::<ClientToServer, _>(&mut r).is_err());
        let mut r: &[u8] = &[0xff, 0xff, 0xff, 0xff];
        assert!(read::<ClientToServer, _>(&mut r).is_err());
        let mut r: &[u8] = &[2, 0, 0, 0, 0xff, 0xff];
        assert!(read::<ClientToServer, _>(&mut r).is_err());
        let mut r: &[u8] = &[1, 0];
        assert!(read::<ClientToServer, _>(&mut r).is_err());
    }
}
